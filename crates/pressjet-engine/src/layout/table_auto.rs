//! Automatic table layout: the columns of a table sized by their content, as a browser sizes a
//! `table-layout: auto` table, on top of the flexbox rows the rest of the engine lays out.
//!
//! A table with `autoTableColumns` measures the narrowest and widest content of each column
//! once, from its cells that span one column, and each cell then takes flex factors that make
//! a row share its width as the browser's algorithm does.

use std::cell::OnceCell;
use std::rc::Rc;

use taffy::prelude::{AvailableSpace, length};

use super::engine::content_width;
use super::tree::Node;

/// The most cells of one table that are measured. A browser measures every cell; past this
/// many the columns are already settled in practice, and measuring each of thousands more
/// would make a long table's layout cost grow with every row twice over.
const MEASURED_CELLS: usize = 2000;

/// What an automatic table measures once and shares with the copies pagination makes of it.
#[derive(Default)]
pub(super) struct AutoTable {
    /// The narrowest and widest content of each column (see [`columns`]).
    pub(super) columns: OnceCell<Rc<[(f32, f32)]>>,
    /// The table's width when its style gives none (see [`width`]).
    width: OnceCell<f32>,
}

/// The width of an automatic table whose style gives none: its widest content, so that,
/// limited by its `maxWidth`, it is as wide as its content up to its room, as a browser sizes
/// a table with `width: auto`. It is measured from the rows that hold the first
/// [`MEASURED_CELLS`] cells, once for the table, so a pass over each page does not measure the
/// table's content again.
pub(super) fn width(table: &Node, measured: &AutoTable) -> f32 {
    *measured.width.get_or_init(|| {
        let mut cells = 0;
        let rows = table
            .children
            .iter()
            .take_while(|row| {
                let measured = cells < MEASURED_CELLS;
                cells += row.children.len().max(1);
                measured
            })
            .count();
        super::engine::table_width(table, rows)
    })
}

/// The narrowest and widest content of each column of `table` (min-content, max-content), from
/// its first [`MEASURED_CELLS`] cells that span one column, as a browser's automatic table
/// layout measures them. Only the table's own cells count: a table nested in a cell measures
/// its own columns when the cell is measured.
pub(super) fn columns(table: &Node) -> Rc<[(f32, f32)]> {
    let mut columns: Vec<(f32, f32)> = Vec::new();

    for cell in table.children.iter().flat_map(|row| row.children.iter()).take(MEASURED_CELLS) {
        let Some(column) = cell.shared_column.map(usize::from).filter(|_| cell.span == 1) else {
            continue;
        };
        if columns.len() <= column {
            columns.resize(column + 1, (0.0, 0.0));
        }
        let least = content_width(cell, AvailableSpace::MinContent);
        let most = content_width(cell, AvailableSpace::MaxContent).max(least);
        let (narrowest, widest) = &mut columns[column];
        *narrowest = narrowest.max(least);
        *widest = widest.max(most);
    }

    columns.into()
}

/// A table cell's flex sizes, so that a row of them shares its width as automatic table layout
/// does: each column takes its widest content and the room left over in proportion to it, or,
/// short of that, its narrowest content and a share of the room by how much wider it would be.
/// Starting from the widest content, growing by it and shrinking by the part above the
/// narrowest, with the narrowest as the least, flexbox gives exactly that in either case.
pub(super) fn size_cell(cell: &Node, columns: &[(f32, f32)], style: &mut taffy::Style) {
    let Some(first) = cell.shared_column.map(usize::from) else { return };
    let end = (first + usize::from(cell.span)).min(columns.len());
    let Some(spanned) = columns.get(first..end).filter(|spanned| !spanned.is_empty()) else {
        return;
    };
    let (least, most) = spanned
        .iter()
        .fold((0.0, 0.0), |(least, most), (narrowest, widest)| (least + narrowest, most + widest));

    // Flexbox gives out only part of the room when the factors sum to less than one, so the
    // shrink factors are scaled up together; their proportions are what count.
    const SCALE: f32 = 1000.0;
    style.flex_basis = length(most);
    style.flex_grow = most;
    style.flex_shrink = if most > 0.0 { SCALE * (most - least) / most } else { 0.0 };
    style.min_size.width = length(least);
}
