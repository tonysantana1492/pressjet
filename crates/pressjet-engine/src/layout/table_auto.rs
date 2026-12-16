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

/// What an automatic table measures once and shares with the copies pagination makes of it.
#[derive(Default)]
pub(super) struct AutoTable {
    /// The narrowest and widest content of each column (see [`columns`]).
    pub(super) columns: OnceCell<Rc<[(f32, f32)]>>,
    /// The table's narrowest and widest content, for a style that gives no width (see
    /// [`width`]).
    least: OnceCell<f32>,
    most: OnceCell<f32>,
}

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

/// The narrowest and widest content of each column of `table` (min-content, max-content), from
/// every cell that spans one column, as a browser's automatic table layout measures them. Each
/// cell is measured once: the result is kept for the table (see [`AutoTable`]), so the cost
/// grows with the number of cells, not with cells times pages. Only the table's own cells
/// count: a table nested in a cell measures its own columns when the cell is measured.
pub(super) fn columns(table: &Node) -> Rc<[(f32, f32)]> {
    let mut columns: Vec<(f32, f32)> = Vec::new();

    // A columns view is no row: what it holds is measured as its own content.
    let rows = table.children.iter().filter(|row| row.columns.is_none());
    for cell in rows.flat_map(|row| row.children.iter()) {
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
/// narrowest, with the narrowest as the least, flexbox gives exactly that in either case. When
/// no column has any content, the columns share a table's width equally, as in a browser.
pub(super) fn size_cell(cell: &Node, columns: &[(f32, f32)], style: &mut taffy::Style) {
    let Some((least, most)) = spanned(cell, columns) else { return };

    // Flexbox gives out only part of the room when the factors sum to less than one, so the
    // shrink factors are scaled up together; their proportions are what count.
    const SCALE: f32 = 1000.0;
    // Below this, the widest content of all the columns together counts as none.
    const EMPTY: f32 = 0.001;
    let empty = columns.iter().map(|(_, widest)| widest).sum::<f32>() < EMPTY;
    style.flex_basis = length(most);
    style.flex_grow = if empty {
        // One share for each column the cell spans in the table.
        let first = cell.shared_column.map_or(0, usize::from);
        usize::from(cell.span).min(columns.len().saturating_sub(first)) as f32
    } else {
        most
    };
    style.flex_shrink = if most > 0.0 { SCALE * (most - least) / most } else { 0.0 };
    style.min_size.width = length(least);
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
