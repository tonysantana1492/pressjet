//! A group of HTML table rows whose cells share layout tracks.

use serde_json::Value;
use taffy::prelude::{GridTemplateComponent, auto, fr, length, minmax, percent};

use super::table_auto::EMPTY;

const MAX_COLUMNS: usize = 256;
const MAX_ROWS: usize = 1024;

#[derive(Clone, Copy)]
enum Track {
    Points(f32),
    Fraction(f32),
    Weight(f32),
}

impl Track {
    fn read(value: &Value) -> Option<Self> {
        if let Some(weight) = value.as_f64().filter(|weight| (0.01..=10_000.0).contains(weight)) {
            return Some(Self::Weight(weight as f32));
        }
        let value = value.as_str()?;
        if let Some(fraction) = value.strip_suffix('%') {
            return fraction
                .parse::<f32>()
                .ok()
                .filter(|n| (0.0..=100.0).contains(n))
                .map(|n| Self::Fraction(n / 100.0));
        }
        value
            .strip_suffix("pt")?
            .parse::<f32>()
            .ok()
            .filter(|n| (0.0..=100_000.0).contains(n))
            .map(Self::Points)
    }
}

pub(super) struct Cell {
    pub column: i16,
    pub width: u16,
    pub height: u16,
}

pub(super) struct Grid {
    tracks: Vec<Track>,
    pub rows: Vec<Vec<Cell>>,
}

pub(crate) fn column_units(value: &Value) -> Option<usize> {
    tracks(value)?
        .iter()
        .map(|value| Track::read(value).map(|_| value.as_str().map_or(10, str::len)))
        .sum()
}

fn tracks(value: &Value) -> Option<&[Value]> {
    let values = value.as_array()?;
    (1..=MAX_COLUMNS).contains(&values.len()).then_some(values)
}

impl Grid {
    pub(super) fn read(columns: &Value, rows: &[Value]) -> Result<Self, &'static str> {
        let tracks = tracks(columns).ok_or("a table grid needs 1 to 256 columns")?;
        let mut tracks: Vec<Track> = tracks
            .iter()
            .map(Track::read)
            .collect::<Option<_>>()
            .ok_or("a table column is a positive track weight, point length or percentage")?;
        if !(1..=MAX_ROWS).contains(&rows.len()) {
            return Err("a table grid needs 1 to 1024 rows");
        }
        // Resolve spans in source order. Mirror the physical tracks and the whole
        // occupied interval together, keeping the reading order of tagged cells.
        let rtl =
            rows.iter().all(|row| row["properties"]["style"]["flexDirection"] == "row-reverse");
        if rtl {
            tracks.reverse();
        }
        let mut occupied = vec![0; tracks.len()];
        let mut placements = Vec::with_capacity(rows.len());
        for (index, row) in rows.iter().enumerate() {
            if row["type"] != "view" || row["properties"]["role"] != "row" {
                return Err("a table grid contains views with the row role");
            }
            let cells = row["children"].as_array().ok_or("a table row needs a children array")?;
            let mut column = 0;
            let mut placed = Vec::with_capacity(cells.len().min(tracks.len()));
            for cell in cells {
                let props = &cell["properties"];
                if !matches!(props["role"].as_str(), Some("cell" | "headerCell")) {
                    return Err("a table grid row contains table cells");
                }
                let width = cell_span(&props["columnSpan"])?;
                let height = cell_span(&props["rowSpan"])?;
                while occupied.get(column).is_some_and(|last| *last > index) {
                    column += 1;
                }
                let end = column + width;
                let slots =
                    occupied.get_mut(column..end).ok_or("cells exceed the table column count")?;
                if index + height > rows.len() || slots.iter().any(|last| *last > index) {
                    return Err("table cells overlap or span past the row group");
                }
                slots.fill(index + height);
                placed.push(Cell {
                    column: (if rtl { tracks.len() - end } else { column }) as i16 + 1,
                    width: width as u16,
                    height: height as u16,
                });
                column = end;
            }
            placements.push(placed);
        }
        Ok(Self { tracks, rows: placements })
    }

    pub(super) fn columns(&self) -> Vec<GridTemplateComponent<String>> {
        self.tracks
            .iter()
            .map(|track| match *track {
                Track::Points(points) => length(points),
                Track::Fraction(fraction) => percent(fraction),
                // As in a browser's automatic table layout, a weighted column shares the free
                // space but is never narrower than its longest word.
                Track::Weight(weight) => minmax(auto(), fr(weight)),
            })
            .collect()
    }

    /// The tracks of a group of joined rows in an automatic table, the same for every group of
    /// the table: its weighted columns take the narrowest and widest content that `columns`
    /// gives for the whole table, not the group's own.
    ///
    /// With the group's `content` width known they are as wide as a browser makes them
    /// ([`Self::widths`]), as parts of that width: a share is not a length, so the tracks give
    /// the group no width of their own where its container asks for its content. Until a pass
    /// has found the width, and to measure the table itself, the columns share the room by their
    /// widest content and keep their narrowest: the same widths when the widest content fits.
    pub(super) fn shared_columns(
        &self,
        columns: &[(f32, f32)],
        content: Option<f32>,
        gap: f32,
    ) -> Vec<GridTemplateComponent<String>> {
        if let Some(content) = content.filter(|content| *content > 0.0) {
            let widths = self.widths(columns, content, gap).into_iter().enumerate();
            return widths
                .map(|(index, width)| match self.tracks[index] {
                    Track::Points(points) => length(points),
                    Track::Fraction(fraction) => percent(fraction),
                    Track::Weight(_) => percent(width / content),
                })
                .collect();
        }
        let empty = self.weighted(columns).map(|(_, most)| most).sum::<f32>() < EMPTY;

        self.tracks
            .iter()
            .enumerate()
            .map(|(index, track)| match *track {
                Track::Points(points) => length(points),
                Track::Fraction(fraction) => percent(fraction),
                Track::Weight(_) if empty => minmax(length(0.0), fr(1.0)),
                Track::Weight(_) => {
                    let (least, most) = columns.get(index).copied().unwrap_or_default();
                    minmax(length(least), fr(most))
                }
            })
            .collect()
    }

    /// The width of each column in a group `content` points wide, as a browser's automatic table
    /// layout gives it: the stated widths first, then the weighted columns, which take their
    /// widest content and a share of the room left over in proportion to it, or, short of that,
    /// their narrowest content and a share of the room by how much wider they would be.
    fn widths(&self, columns: &[(f32, f32)], content: f32, gap: f32) -> Vec<f32> {
        let (least, most) = self
            .weighted(columns)
            .fold((0.0, 0.0), |sums, column| (sums.0 + column.0, sums.1 + column.1));
        let room = self.room(content, gap);
        let weighted = self.weighted(columns).count().max(1) as f32;

        self.tracks
            .iter()
            .enumerate()
            .map(|(index, track)| {
                let (narrowest, widest) = match *track {
                    Track::Points(points) => return points,
                    Track::Fraction(fraction) => return fraction * content,
                    Track::Weight(_) => columns.get(index).copied().unwrap_or_default(),
                };
                if most < EMPTY {
                    room.max(0.0) / weighted
                } else if room >= most {
                    widest * room / most
                } else if room > least {
                    narrowest + (room - least) * (widest - narrowest) / (most - least)
                } else {
                    narrowest
                }
            })
            .collect()
    }

    /// The narrowest and widest content of a whole row: its stated lengths, its weighted columns
    /// and the gaps between them.
    pub(super) fn content(&self, columns: &[(f32, f32)], gap: f32) -> (f32, f32) {
        let stated: f32 = self
            .tracks
            .iter()
            .map(|track| if let Track::Points(points) = track { *points } else { 0.0 })
            .sum();
        let stated = stated + gap * (self.tracks.len() - 1) as f32;

        self.weighted(columns)
            .fold((stated, stated), |sums, (least, most)| (sums.0 + least, sums.1 + most))
    }

    /// The length a column states, if it does, and whether its content sizes it.
    pub(super) fn stated(&self, column: usize) -> (Option<f32>, bool) {
        match self.tracks[column] {
            Track::Points(points) => (Some(points), false),
            Track::Fraction(_) => (None, false),
            Track::Weight(_) => (None, true),
        }
    }

    /// Whether the weighted columns have room for their widest content.
    pub(super) fn fits(&self, columns: &[(f32, f32)], content: f32, gap: f32) -> bool {
        self.room(content, gap) >= self.weighted(columns).map(|(_, most)| most).sum()
    }

    /// What a group `content` points wide leaves for its weighted columns.
    fn room(&self, content: f32, gap: f32) -> f32 {
        let stated: f32 = self
            .tracks
            .iter()
            .map(|track| match *track {
                Track::Points(points) => points,
                Track::Fraction(fraction) => fraction * content,
                Track::Weight(_) => 0.0,
            })
            .sum();

        content - stated - gap * (self.tracks.len() - 1) as f32
    }

    /// The narrowest and widest content of each weighted column.
    fn weighted(&self, columns: &[(f32, f32)]) -> impl Iterator<Item = (f32, f32)> {
        self.tracks
            .iter()
            .enumerate()
            .filter(|(_, track)| matches!(track, Track::Weight(_)))
            .map(|(index, _)| columns.get(index).copied().unwrap_or_default())
    }

    pub(super) fn column_count(&self) -> u16 {
        self.tracks.len() as u16
    }
}

fn cell_span(value: &Value) -> Result<usize, &'static str> {
    if value.is_null() {
        return Ok(1);
    }
    value
        .as_u64()
        .filter(|value| (1..=64).contains(value))
        .map(|value| value as usize)
        .ok_or("a table cell span is an integer from 1 to 64")
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::Grid;

    #[test]
    fn reversed_rows_mirror_spanning_cells_and_unequal_tracks_together() {
        let cell = |width, height| {
            json!({"properties": {"role": "cell", "columnSpan": width, "rowSpan": height}})
        };
        let row = |cells| {
            json!({"type": "view", "properties": {
                "role": "row", "style": {"flexDirection": "row-reverse"}
            }, "children": cells})
        };
        let rows = [row(vec![cell(1, 2), cell(2, 1)]), row(vec![cell(1, 1), cell(1, 1)])];
        let grid = Grid::read(&json!(["30pt", "40pt", "50pt"]), &rows).unwrap();
        assert_eq!(grid.stated(0).0, Some(50.0));
        assert_eq!(grid.stated(2).0, Some(30.0));
        assert_eq!(grid.rows[0][0].column, 3);
        assert_eq!(grid.rows[0][1].column, 1);
        assert_eq!(grid.rows[1][0].column, 2);
        assert_eq!(grid.rows[1][1].column, 1);
    }
}
