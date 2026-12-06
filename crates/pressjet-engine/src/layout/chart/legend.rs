//! The legend: a swatch and a name for each series, or for each slice of a pie, in a band beside
//! the plot. Entries sit in cells of one width, so none overlaps another; a name too long for its
//! cell ends in an ellipsis, and entries past the band's room are counted in a last "+N" cell.

use serde_json::json;

use super::{Align, Chart, Drawing, GAP, Label, PALETTE, Place, Rect, rounded};

/// The most of the chart's height a top or bottom legend takes, and of its width a right one.
const BAND_SHARE: f64 = 0.3;
const COLUMN_SHARE: f64 = 0.35;
/// The narrowest cell, as a multiple of the font size.
const MINIMUM_CELL: f64 = 4.0;

/// The name and color of each legend entry.
pub(super) fn entries(chart: &Chart) -> Vec<(String, String)> {
    if chart.kind.is_round() {
        return chart
            .categories
            .iter()
            .flatten()
            .enumerate()
            .map(|(index, name)| (name.clone(), PALETTE[index % PALETTE.len()].to_owned()))
            .collect();
    }

    let series = chart.series.iter().map(|series| (series.name.clone(), series.color.clone()));
    let points = chart.points.iter().map(|series| (series.name.clone(), series.color.clone()));

    series.chain(points).collect()
}

/// Lays out the legend and returns what is left of the chart's box for the plot.
pub(super) fn place(chart: &Chart, entries: &[(String, String)], drawing: &mut Drawing) -> Rect {
    let whole = Rect { x: 0.0, y: 0.0, width: drawing.width, height: drawing.height };

    if chart.legend == Place::None || entries.is_empty() {
        return whole;
    }

    let size = drawing.font_size;
    let line = drawing.line_height();
    let swatch = size * 0.8;
    // A swatch, the space after it, the name, and the space before the next cell.
    let natural = drawing.widest(entries.iter().map(|(name, _)| name)) + swatch + size * 0.4 + size;
    let (cell, columns, most_rows) = if chart.legend == Place::Right {
        // On a narrow chart the share falls below the floor; the share wins.
        let cell = natural.max(MINIMUM_CELL * size).min(whole.width * COLUMN_SHARE);

        (cell, 1, (whole.height / line).floor().max(1.0) as usize)
    } else {
        let cell = natural.max(MINIMUM_CELL * size).min(whole.width);
        let columns = (whole.width / cell).floor().max(1.0) as usize;

        (cell, columns, (whole.height * BAND_SHARE / line).floor().max(1.0) as usize)
    };
    let room = columns * most_rows;
    let (shown, more) = if entries.len() <= room {
        (entries.len(), 0)
    } else {
        (room - 1, entries.len() + 1 - room)
    };
    let cells = shown + usize::from(more > 0);
    let rows = cells.div_ceil(columns);
    let used = columns.min(cells) as f64 * cell;
    let (left, top, rest) = match chart.legend {
        Place::Right => (
            whole.right() - cell,
            (whole.height - rows as f64 * line) / 2.0,
            Rect { width: whole.width - cell - GAP, ..whole },
        ),
        Place::Top => {
            let band = rows as f64 * line + GAP;

            (
                (whole.width - used) / 2.0,
                0.0,
                Rect { y: band, height: whole.height - band, ..whole },
            )
        }
        _ => {
            let band = rows as f64 * line + GAP;

            (
                (whole.width - used) / 2.0,
                whole.height - rows as f64 * line,
                Rect { height: whole.height - band, ..whole },
            )
        }
    };
    let inner = cell - size;
    let at = |index: usize| {
        (left + (index % columns) as f64 * cell, top + (index / columns) as f64 * line)
    };

    for (index, (name, color)) in entries.iter().take(shown).enumerate() {
        let (x, y) = at(index);
        let children = if name.is_empty() { json!([]) } else { json!([name]) };

        drawing.labels.push(json!({ "type": "view", "properties": { "role": "artifact", "style": {
            "position": "absolute", "left": rounded(x), "top": rounded(y), "width": rounded(inner),
            "height": rounded(line), "flexDirection": "row", "alignItems": "center",
        } }, "children": [
            { "type": "view", "properties": { "style": {
                "width": rounded(swatch), "height": rounded(swatch), "backgroundColor": color,
                "borderRadius": rounded(swatch / 4.0), "marginRight": rounded(size * 0.4),
            } }, "children": [] },
            { "type": "text", "properties": { "role": "artifact", "style": {
                "width": rounded(inner - swatch - size * 0.4), "maxLines": 1,
                "textOverflow": "ellipsis",
            } }, "children": children },
        ] }));
    }

    if more > 0 {
        let (x, y) = at(shown);
        let rect = Rect { x, y, width: inner, height: line };

        drawing.label(Label::line(format!("+{more}"), rect, Align::Left));
    }

    rest
}
