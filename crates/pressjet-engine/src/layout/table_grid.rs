//! A group of HTML table rows whose cells share layout tracks.

use serde_json::Value;
use taffy::prelude::{GridTemplateComponent, auto, fr, length, minmax, percent};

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
        let tracks: Vec<Track> = tracks
            .iter()
            .map(Track::read)
            .collect::<Option<_>>()
            .ok_or("a table column is a positive track weight, point length or percentage")?;
        if !(1..=MAX_ROWS).contains(&rows.len()) {
            return Err("a table grid needs 1 to 1024 rows");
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
                    column: (column + 1) as i16,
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
