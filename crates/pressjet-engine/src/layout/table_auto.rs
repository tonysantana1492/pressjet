//! Automatic table layout: the columns of a table sized by their content, as a browser sizes a
//! `table-layout: auto` table, on top of the flexbox rows the rest of the engine lays out.
//!
//! A table with `autoTableColumns` measures the narrowest and widest content of each column
//! once, from its cells that span one column, and each cell then takes flex factors that make
//! a row share its width as the browser's algorithm does.

use std::cell::{Cell, OnceCell};
use std::rc::Rc;

use taffy::prelude::{AvailableSpace, BoxSizing, Dimension, length, percent};

use super::engine::cell_width;
use super::style::{BOTTOM, LEFT, Length, RIGHT, TOP};
use super::tree::Node;

/// What an automatic table measures once and shares with the copies pagination makes of it.
#[derive(Default)]
pub(super) struct AutoTable {
    /// The narrowest and widest content of each column (see [`columns`]).
    pub(super) columns: OnceCell<Rc<[(f32, f32)]>>,
    /// What the cells of each column state for its width (see [`stated`]).
    pub(super) stated: OnceCell<Rc<[Stated]>>,
    /// The table's narrowest and widest content, for a style that gives no width (see
    /// [`width`]).
    least: OnceCell<f32>,
    most: OnceCell<f32>,
    /// Fixed outer edge excluded from proportional column weights.
    frame: OnceCell<f32>,
    /// The content width its groups of joined rows had in the last pass, which the next one
    /// sizes their columns for.
    pub(super) room: Cell<Option<f32>>,
}

/// In uniform collapsed rows the compiler paints the leading border once
/// on the first cell, and a trailing border on every cell. The two outside
/// halves are part of the box but take no share of extra column width.
pub(super) fn leading_frame(table: &Node) -> f32 {
    let Some(auto) = table.auto_table.as_ref() else { return 0. };
    *auto.frame.get_or_init(|| {
        let mut frame = None;
        for row in table.children.iter() {
            if row.table_grid.is_some() || gap(row) != 0. {
                return 0.;
            }
            for cell in row.children.iter() {
                let Some(col) = cell.shared_column else { return 0. };
                let [_, right, _, left] = cell.style.border_width;
                let (left, right) = if row.style.direction == super::style::Direction::RowReverse {
                    (right, left)
                } else {
                    (left, right)
                };
                if !cell.style.pixel_metrics
                    || right <= 0.
                    || left != if col == 0 { right } else { 0. }
                    || *frame.get_or_insert(right) != right
                {
                    return 0.;
                }
            }
        }
        frame.unwrap_or_default()
    })
}

/// What the cells of a column state for its width.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) enum Stated {
    #[default]
    Nothing,
    /// Points (`columnWidth`).
    Width,
    /// A part of the table's width (`columnShare`), from 0 to 1.
    Share(f32),
}

/// Below this, the widest content of all the columns together counts as none.
pub(super) const EMPTY: f32 = 0.001;

/// The width of an automatic table whose style gives none: its widest content, so that,
/// limited by its `maxWidth`, it is as wide as its content up to its room, as a browser sizes
/// a table with `width: auto`; or, where its narrowest content is measured (`least`), that.
/// Each is measured from every row, once for the table, so a pass over each page does not
/// measure the table's content again.
pub(super) fn width(table: &Node, measured: &AutoTable, least: bool) -> f32 {
    let (width, space) = if least {
        (&measured.least, AvailableSpace::MinContent)
    } else {
        (&measured.most, AvailableSpace::MaxContent)
    };
    *width.get_or_init(|| super::engine::table_width(table, space))
}

/// `width`, the widest content of an automatic table without a width, or, where columns state a
/// share of it, the width at which each share holds its column's widest content and the rest
/// holds the other columns', as Chromium sizes the table.
pub(super) fn width_for_shares(columns: &[(f32, f32)], stated: &[Stated], width: f32) -> f32 {
    let content: f32 = columns.iter().map(|(_, widest)| widest).sum();
    width + needed_by_shares(columns, stated) - content
}

/// The width all the columns together need for the shares to hold (see [`width_for_shares`]).
fn needed_by_shares(columns: &[(f32, f32)], stated: &[Stated]) -> f32 {
    /// Wider than any page: the shares leave nothing for the other columns, so the table takes
    /// the room it has.
    const UNLIMITED: f32 = 100_000.0;
    const ROUNDING: f32 = 0.02;

    let content: f32 = columns.iter().map(|(_, widest)| widest).sum();
    let (mut shares, mut others, mut needed) = (0.0, 0.0, content);
    for (column, (_, widest)) in columns.iter().enumerate() {
        match stated.get(column) {
            Some(Stated::Share(share)) => {
                shares += share;
                if *share > 0.0 {
                    needed = needed.max(widest / share);
                } else if *widest > EMPTY {
                    // The columns before it took the whole table: no width leaves it its content.
                    needed = UNLIMITED;
                }
            }
            _ => others += widest,
        }
    }
    if shares > 0.0 && others > EMPTY {
        needed = needed.max(others / (1.0 - shares).max(others / UNLIMITED));
    }
    if needed > content {
        // The column that asks for the most gets its content back as a share of this width: no
        // rounding may leave it less.
        needed += ROUNDING;
    }
    needed.min(UNLIMITED)
}

/// The narrowest and widest content of each column of `table` (min-content, max-content), from
/// every cell that spans one column, as a browser's automatic table layout measures them. Each
/// cell is measured once: the result is kept for the table (see [`AutoTable`]), so the cost
/// grows with the number of cells, not with cells times pages. Only the table's own cells
/// count: a table nested in a cell measures its own columns when the cell is measured.
pub(super) fn columns(table: &Node) -> Rc<[(f32, f32)]> {
    let mut columns: Vec<(f32, f32)> = Vec::new();
    // The cells over several columns of joined rows: the columns their content sizes, and what
    // the others, and the gaps they cover, leave of it.
    let mut spanning: Vec<(Vec<usize>, f32, f32)> = Vec::new();

    let stated_widths = stated_widths(table);
    let stated = stated(table);
    let constrained = matches!(table.style.width, Some(Length::Points(_) | Length::Fraction(_)));
    let measured = |cell: &Node| {
        // For HTML cells whose edges already fall on the CSS layout grid,
        // round intrinsic contributions outwards before sharing a colspan.
        // Keep sub-unit padding/borders fractional until track distribution
        // so rounding the whole box never promotes a partial edge to content.
        // Fractional font sizes produce fractional advances. In a
        // shrink-to-fit table keep their precision until the table's
        // width is known, instead of rounding every column twice.
        let whole_pixels = cell.style.font_size.is_some_and(|size| size % 0.75 == 0.);
        let on_grid = cell.style.pixel_metrics
            && (constrained || whole_pixels)
            && edges(cell) > 0.
            && edges(cell) % super::engine::LAYOUT_UNIT == 0.;
        let width = |space| {
            let mut value = cell_width(cell, space);
            let unit = super::engine::LAYOUT_UNIT;
            // A single untracked run scales linearly. Blink measures it at the
            // layout font size before rounding the intrinsic column contribution.
            if on_grid
                && matches!(table.style.width, Some(Length::Points(_)))
                && cell.children.len() == 1
                && cell.children[0].repeating_table_text
                && let Some(text) = &cell.children[0].text
            {
                let shaped = text.shaped();
                let edge = edges(cell);
                if let [span] = shaped.spans.as_slice()
                    && !span.layout_unit_advances()
                    && span.size >= unit
                    && !shaped.glyphs.iter().any(|g| g.control)
                {
                    // Recover the unrounded width only where this run accounts
                    // for the entire contribution, including a one-word minimum.
                    let raw = super::text::line_width(&shaped.glyphs, false);
                    if (value - edge - raw).abs() < unit {
                        value = edge + raw * ((span.size / unit).floor() * unit / span.size);
                    }
                }
            }
            if on_grid { (value / unit).ceil() * unit } else { value }
        };
        let least = width(AvailableSpace::MinContent);
        (least, width(AvailableSpace::MaxContent).max(least))
    };
    let mut widen = |column: usize, (least, most): (f32, f32)| {
        if columns.len() <= column {
            columns.resize(column + 1, (0.0, 0.0));
        }
        let (narrowest, widest) = &mut columns[column];
        *narrowest = narrowest.max(least);
        *widest = widest.max(most);
    };
    // A columns view is no row: what it holds is measured as its own content.
    for row in table.children.iter().filter(|row| row.columns.is_none()) {
        if let Some(grid) = &row.table_grid {
            let gap = gap(row);
            for (row, positions) in row.children.iter().zip(&grid.rows) {
                for (cell, position) in row.children.iter().zip(positions) {
                    let first = position.column as usize - 1;
                    let span = first..first + usize::from(position.width);
                    if span.len() == 1 {
                        widen(first, measured(cell));
                        continue;
                    }
                    let mut covered = gap * (span.len() - 1) as f32;
                    let mut sized = Vec::with_capacity(span.len());
                    for column in span {
                        widen(column, (0.0, 0.0));
                        match grid.stated(column) {
                            (Some(points), _) => covered += points,
                            (None, true) => sized.push(column),
                            (None, false) => {}
                        }
                    }
                    if !sized.is_empty() {
                        let (least, most) = measured(cell);
                        spanning.push((sized, least - covered, most - covered));
                    }
                }
            }
            continue;
        }
        for cell in row.children.iter() {
            let Some(first) = cell.shared_column.map(usize::from) else { continue };
            if cell.span <= 1 {
                widen(first, measured(cell));
                continue;
            }
            // A cell over several columns widens them as one over joined rows does, so every
            // row lines its columns up with the others.
            let span = first..first + usize::from(cell.span);
            let mut covered = gap(row) * (span.len() - 1) as f32;
            let mut sized = Vec::with_capacity(span.len());
            // Beside shares, a column with a stated width takes its part as they do (see
            // `span_widths`).
            let shared = span.clone().any(|column| is_share(&stated, column));
            for column in span {
                widen(column, (0.0, 0.0));
                match stated_widths.get(column).copied().flatten() {
                    Some(points) if !shared => covered += points,
                    _ => sized.push(column),
                }
            }
            if !sized.is_empty() {
                let (least, most) = measured(cell);
                spanning.push((sized, least - covered, most - covered));
            }
        }
    }

    // A column a cell states a width for (`columnWidth`) is as wide as the widest of them, and
    // as narrow as its content, as Chromium sizes a column with a fixed width: the width
    // stands for its widest content.
    for (column, width) in stated_widths.into_iter().enumerate() {
        if let (Some(width), Some(column)) = (width, columns.get_mut(column)) {
            column.1 = width.max(column.0);
        }
    }

    // A cell over several columns of joined rows widens them, the narrowest cells first, where
    // together they are narrower than its content: each by its share of their widest content.
    let frame = leading_frame(table).min(columns.first().map_or(0., |c| c.1));
    spanning.sort_by_key(|(sized, ..)| sized.len());
    for (sized, least, most) in spanning {
        if sized.iter().any(|column| is_share(&stated, *column)) {
            let spanned = |columns: &[(f32, f32)]| -> Vec<(f32, f32, Stated)> {
                let stated = |column| stated.get(column).copied().unwrap_or_default();
                sized.iter().map(|&at| (columns[at].0, columns[at].1, stated(at))).collect()
            };
            if least > sized.iter().map(|&column| columns[column].0).sum() {
                let widths = span_widths(least, &spanned(&columns));
                for (&column, width) in sized.iter().zip(widths) {
                    columns[column].0 = columns[column].0.max(width);
                    columns[column].1 = columns[column].1.max(width);
                }
            }
            if most > sized.iter().map(|&column| columns[column].1).sum() {
                let widths = span_widths(most, &spanned(&columns));
                for (&column, width) in sized.iter().zip(widths) {
                    columns[column].1 = columns[column].1.max(width);
                }
            }
            continue;
        }
        let (narrowest, widest) = sized.iter().fold((0.0, 0.0), |sums, column| {
            (sums.0 + columns[*column].0, sums.1 + columns[*column].1)
        });
        let weight = widest - if sized.contains(&0) { frame } else { 0. };
        for &index in &sized {
            let column = &mut columns[index];
            let share = if weight > EMPTY {
                (column.1 - if index == 0 { frame } else { 0. }).max(0.) / weight
            } else {
                1.0 / sized.len() as f32
            };
            column.0 += (least - narrowest).max(0.0) * share;
            column.1 = (column.1 + (most - widest).max(0.0) * share).max(column.0);
        }
    }

    columns.into()
}

/// Proportional growth of unconstrained collapsed columns in a fixed print box.
/// Keep the leading frame out of the weights and leave the remainder to the last
/// column. Spanning cells use the same tracks as the rows above them.
pub(super) fn print_tracks(
    table: &Node,
    columns: &[(f32, f32)],
    stated: &[Stated],
) -> Option<Vec<f32>> {
    let Some(Length::Points(width)) = table.style.width else { return None };
    if !table.style.chromium_pagination
        || table.style.line_height.is_none()
        || !table.children.front().is_some_and(Node::is_fixed)
        || edges(table) != 0.
        || stated.iter().any(|s| !matches!(s, Stated::Nothing))
    {
        return None;
    }
    let frame = leading_frame(table);
    let unit = super::engine::LAYOUT_UNIT;
    let room = (width / unit).floor() * unit - frame;
    let weight = columns.iter().map(|c| c.1).sum::<f32>() - frame;
    if frame <= 0. || weight <= 0. || room <= weight {
        return None;
    }
    let mut tracks = Vec::with_capacity(columns.len());
    let mut left = width;
    for (index, &(_, most)) in columns.iter().enumerate() {
        let outer = if index == 0 { frame } else { 0. };
        let share = (most - outer) * room / weight;
        let track =
            if index + 1 == columns.len() { left } else { outer + (share / unit).floor() * unit };
        tracks.push(track);
        left -= track;
    }
    Some(tracks)
}

fn is_share(stated: &[Stated], column: usize) -> bool {
    matches!(stated.get(column), Some(Stated::Share(_)))
}

/// Shares `room`, the width a cell over several columns needs, among them, given the narrowest
/// and widest content of each and what it states, as Chromium does where some are parts of the
/// table (CSS Tables 3, "distributing width to columns"): the shares take their part of the room
/// first, then the stated widths, then the content of the others, and what is left goes to the
/// others, or else to the shares, or else to the stated widths, in proportion.
fn span_widths(room: f32, columns: &[(f32, f32, Stated)]) -> Vec<f32> {
    let mut widths: Vec<f32> = columns.iter().map(|(least, ..)| *least).collect();
    let mut left = room - widths.iter().sum::<f32>();
    let wanted = |&(least, most, stated): &(f32, f32, Stated)| match stated {
        Stated::Share(share) => (share * room).max(least),
        _ => most.max(least),
    };
    let rank = |stated: &Stated| match stated {
        Stated::Share(_) => 0,
        Stated::Width => 1,
        Stated::Nothing => 2,
    };
    for step in 0..3 {
        let more: Vec<f32> = columns
            .iter()
            .map(|column| if rank(&column.2) == step { wanted(column) - column.0 } else { 0.0 })
            .collect();
        let total = more.iter().sum::<f32>();
        let part = if total > 0.0 { (left / total).clamp(0.0, 1.0) } else { 0.0 };
        for (width, more) in widths.iter_mut().zip(more) {
            *width += more * part;
        }
        left -= total * part;
    }
    if left <= 0.0 {
        return widths;
    }
    for step in [2, 0, 1] {
        let weight = |column: &(f32, f32, Stated)| match column.2 {
            stated if rank(&stated) != step => 0.0,
            Stated::Share(share) => share,
            _ => column.1,
        };
        let total = columns.iter().map(weight).sum::<f32>();
        if total > 0.0 {
            for (width, column) in widths.iter_mut().zip(columns) {
                *width += left * weight(column) / total;
            }
            break;
        }
    }
    widths
}

/// The widest `columnWidth` that a cell over one column states for each column of `table`.
fn stated_widths(table: &Node) -> Vec<Option<f32>> {
    let mut widths: Vec<Option<f32>> = Vec::new();
    for row in table.children.iter().filter(|row| row.columns.is_none() && row.table_grid.is_none())
    {
        for cell in &row.children {
            let (Some(column), Some(width), 1) = (cell.shared_column, cell.column_width, cell.span)
            else {
                continue;
            };
            let column = usize::from(column);
            if widths.len() <= column {
                widths.resize(column + 1, None);
            }
            widths[column] = Some(widths[column].map_or(width, |known| known.max(width)));
        }
    }
    widths
}

/// What the cells of each column of `table` state for its width. A share counts before a width,
/// the largest of a column's is its own, and those past the whole table are cut to what the
/// columns before them leave, as in Chromium.
pub(super) fn stated(table: &Node) -> Rc<[Stated]> {
    let mut stated: Vec<Stated> = stated_widths(table)
        .into_iter()
        .map(|width| if width.is_some() { Stated::Width } else { Stated::Nothing })
        .collect();
    let rows =
        table.children.iter().filter(|row| row.columns.is_none() && row.table_grid.is_none());
    for cell in rows.flat_map(|row| &row.children) {
        let (Some(column), Some(share), 1) = (cell.shared_column, cell.column_share, cell.span)
        else {
            continue;
        };
        let column = usize::from(column);
        if stated.len() <= column {
            stated.resize(column + 1, Stated::Nothing);
        }
        stated[column] = Stated::Share(match stated[column] {
            Stated::Share(known) => known.max(share),
            _ => share,
        });
    }
    let mut left = 1.0_f32;
    for column in &mut stated {
        if let Stated::Share(share) = column {
            *share = share.min(left);
            left = (left - *share).max(0.0);
        }
    }
    stated.into()
}

/// The space between the columns of a group of joined rows, in points.
pub(super) fn gap(group: &Node) -> f32 {
    match group.style.column_gap {
        Length::Points(points) => points,
        _ => 0.0,
    }
}

/// A table cell's flex sizes, so that a row of them shares its width as automatic table layout
/// does: each column takes its widest content and the room left over in proportion to it, or,
/// short of that, its narrowest content and a share of the room by how much wider it would be.
/// Starting from the widest content, growing by it and shrinking by the part above the
/// narrowest, with the narrowest as the least, flexbox gives exactly that in either case. When
/// no column has any content, the columns share a table's width equally, as in a browser.
///
/// Columns with a stated width (`columnWidth`) are the last to give way, as Chromium's fixed
/// columns are: where other columns can, those take the room left over and give up room first,
/// and the stated ones keep their width; among themselves, stated columns grow and shrink in
/// proportion to it. A column with a share of the table (`columnShare`) takes that part of the
/// row, no less than its narrowest content, and gives way after every other.
pub(super) fn size_cell(
    cell: &Node,
    columns: &[(f32, f32)],
    stated: &[Stated],
    measures: bool,
    frame: f32,
    style: &mut taffy::Style,
) {
    let Some((least, most)) = spanned(cell, columns) else { return };
    // A column is a cell's whole box, whatever its `boxSizing` says of the sizes it states.
    take_border_box(cell, style);

    // Flexbox gives out only part of the room when the factors sum to less than one, so they
    // are scaled up together; their proportions are what count.
    const SCALE: f32 = 1000.0;
    let empty = columns.iter().map(|(_, widest)| widest).sum::<f32>() < EMPTY;
    let first = cell.shared_column.map_or(0, usize::from);
    let end = (first + usize::from(cell.span)).min(columns.len());
    // A share of a width that is being measured means nothing yet.
    let of = |column: usize| match stated.get(column) {
        Some(Stated::Share(_)) if measures => Stated::Nothing,
        stated => stated.copied().unwrap_or_default(),
    };
    let share = (first..end)
        .map(|column| match of(column) {
            Stated::Share(share) => Some(share),
            _ => None,
        })
        .sum::<Option<f32>>()
        .filter(|_| first < end);
    if let Some(share) = share {
        let alone = (0..columns.len()).all(|column| matches!(of(column), Stated::Share(_)));
        style.flex_basis = percent(share);
        // Shares of less than the whole table grow to fill it.
        style.flex_grow = if alone { SCALE * share } else { 0.0 };
        // The shares are of the row less the space between its columns, which they give up in
        // proportion to themselves and not to their content, as flexbox would have it.
        let whole = share * needed_by_shares(columns, stated);
        let edges = edges(cell);
        style.flex_shrink = if whole > edges { whole / (whole - edges) } else { 1.0 };
        style.min_size.width = length(least);
        return;
    }
    let fixed = (first..end).all(|column| of(column) == Stated::Width) && first < end;
    let others = (0..columns.len()).any(|column| of(column) == Stated::Nothing);
    style.flex_basis = length(most);
    style.flex_grow = if empty {
        // One share for each column the cell spans in the table.
        usize::from(cell.span).min(columns.len().saturating_sub(first)) as f32
    } else if fixed && others {
        0.0
    } else if first == 0 {
        (most - frame).max(0.)
    } else {
        most
    };
    // Flexbox shrinks an item in proportion to its factor times its basis less its padding and
    // border, so the factor divides by that: each column gives up room in proportion to its
    // slack, as in Chromium, however much padding its cells have.
    let edges = edges(cell);
    style.flex_shrink = match (fixed, others) {
        // Given up only once the other columns are at their narrowest.
        (true, true) => 0.001,
        (true, false) => SCALE,
        _ if most > edges => SCALE * (most - least) / (most - edges),
        _ => 0.0,
    };
    // Beside columns with a share of the table, which shrink by a factor of 1, the others have
    // to give up all they can first.
    if (0..columns.len()).any(|column| matches!(of(column), Stated::Share(_))) {
        style.flex_shrink *= if fixed && others { SCALE * SCALE } else { SCALE };
    }
    style.min_size.width = length(least);
}

/// Gives a cell over several columns of a table with shares the space between them, `gap` each,
/// which neither its columns nor its shares hold. `fits` is whether the table is no wider than its
/// columns need: what a row has left is then only that space, for the cells over shares to take.
pub(super) fn cover_gaps(
    cell: &Node,
    columns: &[(f32, f32)],
    stated: &[Stated],
    gap: f32,
    fits: bool,
    style: &mut taffy::Style,
) {
    let (Some((least, most)), Some(first)) = (spanned(cell, columns), cell.shared_column) else {
        return;
    };
    let covered = gap * f32::from(cell.span.saturating_sub(1));
    if covered <= 0.0 {
        return;
    }
    style.min_size.width = length(least + covered);
    let first = usize::from(first);
    if !(first..first + usize::from(cell.span)).all(|column| is_share(stated, column)) {
        style.flex_basis = length(most + covered);
    } else if fits && style.flex_grow == 0.0 {
        style.flex_grow = 1_000_000.0 * covered;
    }
}

pub(super) fn has_shares(stated: &[Stated]) -> bool {
    stated.iter().any(|stated| matches!(stated, Stated::Share(_)))
}

/// The padding and border of a node across, in points.
pub(super) fn edges(cell: &Node) -> f32 {
    let points = |length: Length| match length {
        Length::Points(points) => points,
        _ => 0.0,
    };
    points(cell.style.padding[LEFT])
        + points(cell.style.padding[RIGHT])
        + cell.style.border_width[LEFT]
        + cell.style.border_width[RIGHT]
}

/// Makes the sizes of a cell's `style` those of its border box: a `content-box` cell's heights
/// and limits take its padding and border, so its column's width can be set as it is measured.
fn take_border_box(cell: &Node, style: &mut taffy::Style) {
    if style.box_sizing != BoxSizing::ContentBox {
        return;
    }
    let (padding, border) = (&cell.style.padding, &cell.style.border_width);
    let edges = |sides: [usize; 2]| -> f32 {
        sides
            .iter()
            .map(|side| {
                border[*side]
                    + match padding[*side] {
                        Length::Points(points) => points,
                        _ => 0.0,
                    }
            })
            .sum()
    };
    let (across, down) = (edges([LEFT, RIGHT]), edges([TOP, BOTTOM]));
    let points = |size: Option<Length>| match size {
        Some(Length::Points(points)) => Some(points),
        _ => None,
    };
    style.box_sizing = BoxSizing::BorderBox;
    if let Some(height) = points(cell.style.height) {
        style.size.height = Dimension::length(height + down);
    }
    if let Some(height) = points(cell.style.min_height) {
        style.min_size.height = length(height + down);
    }
    if let Some(height) = points(cell.style.max_height) {
        style.max_size.height = length(height + down);
    }
    if let Some(width) = points(cell.style.max_width) {
        style.max_size.width = length(width + across);
    }
}

/// The narrowest and widest content of the columns a table cell spans, together; `None` for a
/// cell in no measured column.
pub(super) fn spanned(cell: &Node, columns: &[(f32, f32)]) -> Option<(f32, f32)> {
    let first = cell.shared_column.map(usize::from)?;
    let end = (first + usize::from(cell.span)).min(columns.len());
    let spanned = columns.get(first..end).filter(|spanned| !spanned.is_empty())?;

    Some(
        spanned.iter().fold((0.0, 0.0), |(least, most), (narrowest, widest)| {
            (least + narrowest, most + widest)
        }),
    )
}
