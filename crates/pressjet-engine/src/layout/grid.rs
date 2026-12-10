//! CSS grid layout: a view with `display: "grid"` places its children on the tracks of
//! `gridTemplateColumns` and `gridTemplateRows`, as Chromium's grid does, through Taffy's grid
//! algorithm. A grid is laid out whole on one page.
//!
//! The style keys read here are kept in [`GridStyle`], apart from [`super::style::Style`], so
//! the many nodes that set none stay small.

use serde_json::Value;
use taffy::Style as TaffyStyle;
use taffy::geometry::Line;
use taffy::prelude::{
    AlignContent, GridAutoFlow, GridPlacement, JustifyContent, MaxTrackSizingFunction,
    MinTrackSizingFunction, TrackSizingFunction, auto, fit_content, fr, length, line, max_content,
    min_content, minmax, percent, span,
};

use super::style::{Length, Style};

/// The most explicit tracks a grid has on one axis.
pub const MAXIMUM_TRACKS: usize = 256;
/// The most children a grid holds.
pub const MAXIMUM_ITEMS: usize = 4096;
/// The largest length, share or percentage a track size takes.
const MAXIMUM_SIZE: f32 = 100_000.0;

/// One grid track's size, as `grid-template-columns` writes it.
#[derive(Clone, Debug, PartialEq)]
pub enum Track {
    Points(f32),
    /// A share of the grid's size: `0.5` is 50%.
    Fraction(f32),
    Fr(f32),
    Auto,
    MinContent,
    MaxContent,
    MinMax(Box<Track>, Box<Track>),
    /// `fit-content()`, up to a length in points.
    FitContent(f32),
}

impl Track {
    pub fn parse(text: &str) -> Option<Track> {
        let text = text.trim();
        if let Some(inner) = text.strip_prefix("minmax(").and_then(|inner| inner.strip_suffix(')'))
        {
            let (low, high) = inner.split_once(',')?;
            let (low, high) = (Track::parse(low)?, Track::parse(high)?);
            // A flexible minimum is not a size, as in CSS, and neither bound nests.
            if matches!(low, Track::Fr(_) | Track::MinMax(..) | Track::FitContent(_))
                || matches!(high, Track::MinMax(..) | Track::FitContent(_))
            {
                return None;
            }
            return Some(Track::MinMax(Box::new(low), Box::new(high)));
        }
        if let Some(inner) =
            text.strip_prefix("fit-content(").and_then(|inner| inner.strip_suffix(')'))
        {
            return match Track::parse(inner)? {
                Track::Points(points) => Some(Track::FitContent(points)),
                _ => None,
            };
        }
        Some(match text {
            "auto" => Track::Auto,
            "min-content" => Track::MinContent,
            "max-content" => Track::MaxContent,
            _ => {
                let (number, unit) = super::style::number_prefix(text)?;
                if !(0.0..=MAXIMUM_SIZE).contains(&number) {
                    return None;
                }
                match unit {
                    "fr" => Track::Fr(number),
                    "%" => Track::Fraction(number / 100.0),
                    "" | "pt" => Track::Points(number),
                    _ => return None,
                }
            }
        })
    }

    /// The tracks of `gridTemplateColumns` or `gridTemplateRows`: an array of up to
    /// [`MAXIMUM_TRACKS`] sizes.
    fn list(value: &Value) -> Option<Vec<Track>> {
        value
            .as_array()
            .filter(|tracks| tracks.len() <= MAXIMUM_TRACKS)?
            .iter()
            .map(|track| track.as_str().and_then(Track::parse))
            .collect()
    }

    fn sizing(&self) -> TrackSizingFunction {
        match self {
            Track::MinMax(low, high) => minmax(low.least(), high.most()),
            // A flexible track is never narrower than its content, as `1fr` is
            // `minmax(auto, 1fr)` in CSS.
            Track::Fr(share) => minmax(auto(), fr(*share)),
            Track::FitContent(points) => minmax(auto(), fit_content(length(*points))),
            other => minmax(other.least(), other.most()),
        }
    }

    fn least(&self) -> MinTrackSizingFunction {
        match *self {
            Track::Points(points) => length(points),
            Track::Fraction(fraction) => percent(fraction),
            Track::MinContent => min_content(),
            Track::MaxContent => max_content(),
            _ => auto(),
        }
    }

    fn most(&self) -> MaxTrackSizingFunction {
        match *self {
            Track::Points(points) => length(points),
            Track::Fraction(fraction) => percent(fraction),
            Track::Fr(share) => fr(share),
            Track::MinContent => min_content(),
            Track::MaxContent => max_content(),
            Track::FitContent(points) => fit_content(length(points)),
            _ => auto(),
        }
    }
}

/// Where a grid item starts or ends on one axis.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GridPlace {
    Auto,
    /// A line, from 1 at the start, or from -1 at the end.
    Line(i16),
    Span(u16),
}

impl GridPlace {
    fn parse(text: &str) -> Option<GridPlace> {
        // A line one past the last explicit track's end, counted from either side.
        const LINES: i16 = MAXIMUM_TRACKS as i16 + 1;

        let text = text.trim();
        if text == "auto" {
            return Some(GridPlace::Auto);
        }
        if let Some(count) = text.strip_prefix("span") {
            return count
                .trim()
                .parse::<u16>()
                .ok()
                .filter(|count| (1..=MAXIMUM_TRACKS as u16).contains(count))
                .map(GridPlace::Span);
        }
        text.parse::<i16>()
            .ok()
            .filter(|line| *line != 0 && (-LINES..=LINES).contains(line))
            .map(GridPlace::Line)
    }

    /// `start / end`, or a start alone.
    pub fn parse_pair(text: &str) -> Option<(GridPlace, GridPlace)> {
        match text.split_once('/') {
            Some((start, end)) => Some((GridPlace::parse(start)?, GridPlace::parse(end)?)),
            None => Some((GridPlace::parse(text)?, GridPlace::Auto)),
        }
    }

    fn placement(self) -> GridPlacement {
        match self {
            GridPlace::Auto => GridPlacement::Auto,
            GridPlace::Line(index) => line(index),
            GridPlace::Span(count) => span(count),
        }
    }
}

/// How a grid places the items it is not told where to put.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GridFlow {
    #[default]
    Row,
    Column,
    RowDense,
    ColumnDense,
}

/// The grid properties of a node: a grid's tracks and flow, and an item's place on its
/// parent's grid.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GridStyle {
    pub columns: Vec<Track>,
    pub rows: Vec<Track>,
    pub auto_columns: Option<Track>,
    pub auto_rows: Option<Track>,
    pub flow: GridFlow,
    pub column: Option<(GridPlace, GridPlace)>,
    pub row: Option<(GridPlace, GridPlace)>,
}

impl GridStyle {
    /// Reads one of the grid's style keys; `Ok(false)` when `key` is not one of them.
    pub(super) fn read(&mut self, key: &str, value: &Value) -> Result<bool, String> {
        match key {
            "gridTemplateColumns" | "gridTemplateRows" => {
                let tracks = Track::list(value).ok_or_else(|| {
                    format!("{key} is an array of at most {MAXIMUM_TRACKS} track sizes")
                })?;
                if key == "gridTemplateColumns" {
                    self.columns = tracks;
                } else {
                    self.rows = tracks;
                }
            }
            "gridAutoColumns" | "gridAutoRows" => {
                let track = value
                    .as_str()
                    .and_then(Track::parse)
                    .ok_or_else(|| format!("{key} is a track size"))?;
                if key == "gridAutoColumns" {
                    self.auto_columns = Some(track);
                } else {
                    self.auto_rows = Some(track);
                }
            }
            "gridAutoFlow" => {
                self.flow = match value.as_str().map(str::trim) {
                    Some("row") => GridFlow::Row,
                    Some("column") => GridFlow::Column,
                    Some("row dense" | "dense") => GridFlow::RowDense,
                    Some("column dense") => GridFlow::ColumnDense,
                    _ => {
                        return Err("gridAutoFlow is row, column, row dense or column dense".into());
                    }
                };
            }
            "gridColumn" | "gridRow" => {
                let place = value.as_str().and_then(GridPlace::parse_pair).ok_or_else(|| {
                    format!(
                        "{key} is a line from -{0} to {0} other than 0, span 1 to {1}, auto, or \
                         start / end",
                        MAXIMUM_TRACKS + 1,
                        MAXIMUM_TRACKS
                    )
                })?;
                if key == "gridColumn" {
                    self.column = Some(place);
                } else {
                    self.row = Some(place);
                }
            }
            _ => return Ok(false),
        }
        Ok(true)
    }
}

/// Gives `style` a grid's tracks and flow, and an item's place, as Taffy takes them.
pub(super) fn apply(grid: &GridStyle, style: &mut TaffyStyle) {
    if !grid.columns.is_empty() {
        style.grid_template_columns =
            grid.columns.iter().map(|track| track.sizing().into()).collect();
    }
    if !grid.rows.is_empty() {
        style.grid_template_rows = grid.rows.iter().map(|track| track.sizing().into()).collect();
    }
    if let Some(track) = &grid.auto_columns {
        style.grid_auto_columns = vec![track.sizing()];
    }
    if let Some(track) = &grid.auto_rows {
        style.grid_auto_rows = vec![track.sizing()];
    }
    style.grid_auto_flow = match grid.flow {
        GridFlow::Row => GridAutoFlow::Row,
        GridFlow::Column => GridAutoFlow::Column,
        GridFlow::RowDense => GridAutoFlow::RowDense,
        GridFlow::ColumnDense => GridAutoFlow::ColumnDense,
    };
    if let Some((start, end)) = grid.column {
        style.grid_column = Line { start: start.placement(), end: end.placement() };
    }
    if let Some((start, end)) = grid.row {
        style.grid_row = Line { start: start.placement(), end: end.placement() };
    }
}

/// Gives a grid item CSS's `auto` minimum size where its style sets none, where every other box
/// starts from zero: a track sized `auto`, or `1fr` (`minmax(auto, 1fr)`), is then never
/// narrower than its items' longest words.
pub(super) fn item(item: &Style, style: &mut TaffyStyle) {
    if item.min_width.is_none() {
        style.min_size.width = auto();
    }
    if item.min_height.is_none() {
        style.min_size.height = auto();
    }
}

/// Sizes an automatic table without a width that is a grid item as CSS sizes a table there:
/// stretched to its track, but no narrower than its narrowest content and no wider than its
/// widest (or its `maxWidth` in points). Those are then its contributions to the track sizes,
/// so a `1fr` or `auto` track narrower than its widest content makes it wrap.
pub(super) fn fit_table(table: &Style, least: f32, most: f32, style: &mut TaffyStyle) {
    style.min_size.width = length(least);
    let most = match table.max_width {
        Some(Length::Points(points)) => points.min(most),
        _ => most,
    };
    style.max_size.width = length(most.max(least));
}

/// Gives a grid container CSS's `normal` content distribution, which stretches its `auto`
/// tracks into free space, where a flex container starts its lines at the start. A
/// `justifyContent` the style sets keeps its alignment, `flex-start` as CSS's `start`.
pub(super) fn contain(grid: &Style, style: &mut TaffyStyle) {
    style.align_content = AlignContent::NORMAL;
    if !grid.justify_content_set {
        style.justify_content = JustifyContent::NORMAL;
    } else if style.justify_content == JustifyContent::FLEX_START {
        style.justify_content = JustifyContent::START;
    }
}
