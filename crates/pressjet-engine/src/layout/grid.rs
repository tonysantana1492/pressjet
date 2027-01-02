//! CSS grid layout: a view with `display: "grid"` places its children on the tracks of
//! `gridTemplateColumns` and `gridTemplateRows`, as Chromium's grid does, through Taffy's grid
//! algorithm. A grid taller than the page breaks between its rows: [`rows`] reads its row bands
//! from the laid-out items, pagination cuts between two of them, and [`split`] gives the part
//! that moves on the tracks and lines that keep every item in the place and the column it had.
//!
//! The style keys read here are kept in [`GridStyle`], apart from [`super::style::Style`], so
//! the many nodes that set none stay small.

use std::collections::VecDeque;
use std::ops::Range;
use std::rc::Rc;

use serde_json::Value;
use taffy::Style as TaffyStyle;
use taffy::geometry::Line;
use taffy::prelude::{
    AlignContent, GridAutoFlow, GridPlacement, JustifyContent, MaxTrackSizingFunction,
    MinTrackSizingFunction, TrackSizingFunction, auto, fit_content, fr, length, line, max_content,
    min_content, minmax, percent, span,
};

use super::style::{BOTTOM, Length, Style, TOP};
use super::tree::{Kind, Node};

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
    /// One track size: a size, `minmax()` of two sizes whose minimum is not a share, or
    /// `fit-content()` of points. Neither function nests, as in CSS, so reading one never
    /// recurses, however deep the text nests them.
    pub fn parse(text: &str) -> Option<Track> {
        let text = text.trim();
        if let Some(inner) = text.strip_prefix("minmax(").and_then(|inner| inner.strip_suffix(')'))
        {
            let (low, high) = inner.split_once(',')?;
            let (low, high) = (Track::size(low)?, Track::size(high)?);
            // A flexible minimum is not a size, as in CSS.
            if matches!(low, Track::Fr(_)) {
                return None;
            }
            return Some(Track::MinMax(Box::new(low), Box::new(high)));
        }
        if let Some(inner) =
            text.strip_prefix("fit-content(").and_then(|inner| inner.strip_suffix(')'))
        {
            return match Track::size(inner)? {
                Track::Points(points) => Some(Track::FitContent(points)),
                _ => None,
            };
        }
        Track::size(text)
    }

    /// A track size that is not a function: points, a percentage, a share or a content keyword.
    fn size(text: &str) -> Option<Track> {
        Some(match text.trim() {
            "auto" => Track::Auto,
            "min-content" => Track::MinContent,
            "max-content" => Track::MaxContent,
            text => {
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
                    Some("row dense") => GridFlow::RowDense,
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
/// so a `1fr` or `auto` track narrower than its widest content makes it wrap. A `minWidth` in
/// points wider than its narrowest content holds.
pub(super) fn fit_table(table: &Style, least: f32, most: f32, style: &mut TaffyStyle) {
    let least = match table.min_width {
        Some(Length::Points(points)) => points.max(least),
        _ => least,
    };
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

/// The number of columns of a grid style whose columns are all of a set size and whose rows,
/// placed in turn, take their height from their own items alone: none flexible, and none
/// written but those every item flows into as an `auto` row.
pub(super) fn fixed_columns(grid: &GridStyle) -> Option<usize> {
    let flexible = |track: &Track| match track {
        Track::Fr(_) => true,
        Track::MinMax(low, high) => matches!(**low, Track::Fr(_)) || matches!(**high, Track::Fr(_)),
        _ => false,
    };

    (!grid.columns.is_empty()
        && grid.columns.iter().all(|track| matches!(track, Track::Points(_)))
        && grid.rows.is_empty()
        && grid.flow == GridFlow::Row
        && !grid.auto_rows.as_ref().is_some_and(flexible))
    .then_some(grid.columns.len())
}

/// The tracks a grid was laid out with, as Taffy placed them: what a cut across pages keeps.
#[derive(Debug, PartialEq)]
pub struct LaidTracks {
    /// The width of every column, the implicit ones included, in order.
    columns: Vec<f32>,
    /// The implicit columns before the explicit grid's first line.
    leading_columns: usize,
    /// Where each row starts and ends, from the top of the grid's border box.
    rows: Vec<(f32, f32)>,
    /// The implicit rows before the explicit grid's first line.
    leading_rows: usize,
}

/// The tracks Taffy laid a grid out with.
pub(super) fn laid_tracks(info: &taffy::DetailedLayoutInfo) -> Option<Rc<LaidTracks>> {
    let taffy::DetailedLayoutInfo::Grid(info) = info else { return None };
    let (columns, rows) = (&info.columns, &info.rows);

    Some(Rc::new(LaidTracks {
        columns: columns.positions.iter().map(|track| (track.end - track.start).max(0.0)).collect(),
        leading_columns: usize::from(columns.negative_implicit_tracks),
        rows: rows.positions.iter().map(|track| (track.start, track.end)).collect(),
        leading_rows: usize::from(rows.negative_implicit_tracks),
    }))
}

/// How far a cut may pass an edge and still fall on it.
const SLACK: f32 = 0.01;

/// Whether a grid child is placed on the grid: neither repeated on every page nor absolute.
pub(super) fn placed(child: &Node) -> bool {
    !child.is_fixed() && !child.style.absolute
}

/// The top and bottom of a grid child's margin box, from the top of the grid's border box.
fn extent(child: &Node) -> (f32, f32) {
    let frame = &child.frame;
    (frame.top - frame.margin[TOP], frame.top + frame.height + frame.margin[BOTTOM])
}

/// The laid-out grid's row bands, as ranges of child indices in visual order: a page cut may
/// fall between two bands and nowhere else between the items. An item spanning rows belongs to
/// the band where it starts and makes the bands it covers one band, and so does an item placed
/// above items written before it, as no cut keeps it on the page while they move on. Only the
/// items the last pass laid out are in a band.
pub(super) fn rows(grid: &Node) -> Vec<Range<usize>> {
    // The items a windowed pass left out follow the last band; their frames are not this pass's.
    let laid = grid.window_end.min(grid.children.len());
    let children = grid.children.range(..laid);
    // The highest top of the placed children from each index on.
    let mut highest = vec![f32::INFINITY; laid + 1];
    for (index, child) in children.clone().enumerate().rev() {
        highest[index] = highest[index + 1];
        if placed(child) {
            highest[index] = highest[index].min(extent(child).0);
        }
    }

    let mut bands = Vec::new();
    let mut start = 0;
    let mut bottom: Option<f32> = None;
    for (index, child) in children.enumerate() {
        if !placed(child) {
            continue;
        }
        if bottom.is_some_and(|bottom| bottom <= highest[index] + SLACK) {
            bands.push(start..index);
            start = index;
        }
        let end = extent(child).1;
        bottom = Some(bottom.map_or(end, |bottom| bottom.max(end)));
    }
    if start < laid {
        bands.push(start..laid);
    }
    bands
}

/// The top and bottom of a band's placed items' border boxes, from the top of the grid's.
pub(super) fn band_extent(grid: &Node, band: &Range<usize>) -> Option<(f32, f32)> {
    grid.children.range(band.clone()).filter(|child| placed(child)).fold(None, |reach, child| {
        let (top, bottom) = (child.frame.top, child.frame.top + child.frame.height);
        Some(
            reach.map_or((top, bottom), |(least, most): (f32, f32)| {
                (least.min(top), most.max(bottom))
            }),
        )
    })
}

/// Where a page cut divides a grid: before the row band that starts at `band_top`, from the top
/// of its border box. `kept_bottom` is where the part that stays ends when the cut falls between
/// bands; a band too tall for a page is cut through its items, and the part that stays then
/// reaches the cut. `torn_from` is the first child of that band: the items of it that stay
/// whole leave a [`place_holder`] in the rest.
#[derive(Clone, Copy, Debug)]
pub(super) struct GridCut {
    pub band_top: f32,
    pub kept_bottom: Option<f32>,
    pub torn_from: Option<usize>,
}

/// What the rest of a grid holds where an item of its torn band stayed whole on the page: an
/// empty box on the item's grid lines, which draws nothing and keeps the items after it in the
/// columns they were placed in, as the item's place in the band carries on to the next page.
/// It carries no id of its own: inspection and checks pass over it, as no source drew it.
pub(super) fn place_holder(item: &Node) -> Node {
    Node {
        id: super::tree::PLACE_HOLDER,
        kind: Kind::View,
        style: Style { grid: item.style.grid.clone(), ..Style::default() },
        fixed: None,
        hide_on_first_page: false,
        wrap: true,
        keep_together: false,
        keep_with_next: false,
        repeat_at_foot: false,
        role: None,
        anchor: None,
        page_break: false,
        breaks_inside: false,
        forced_start: false,
        children: VecDeque::new(),
        window_end: 0,
        child_scan: Default::default(),
        measured: false,
        numbered: false,
        text: None,
        page_number_text: None,
        paged: None,
        paged_flags: 0,
        picture: None,
        vector: None,
        image_link: None,
        barcode: None,
        field: None,
        table_grid: None,
        has_table_grid: false,
        grid_tracks: None,
        shared_columns: None,
        shared_column: None,
        repeat_bottom_rule: false,
        repeating_table_text: false,
        rtl_print_column: false,
        resize_grip: false,
        column_width: None,
        column_share: None,
        shrinks_to_fit: false,
        auto_table: None,
        measures_least: false,
        continues_text: false,
        adjusts: false,
        holds_limited: false,
        follows: None,
        nudge: 0.0,
        widest: None,
        flex_floor: None,
        flex_lift: 0.0,
        inline_middle: None,
        holds_float: false,
        floats_held: 0,
        least_width: None,
        span: 1,
        columns: None,
        holds_columns: false,
        spans_columns: false,
        page_margin: false,
        frame: item.frame,
        lines: super::tree::no_lines(),
        lines_kept: false,
        resume: None,
        bands: super::tree::no_bands(),
        unsettled: false,
        paint_index: item.paint_index,
    }
}

/// Gives the two parts of a grid cut across pages the tracks and lines that keep each item where
/// it was: both keep the grid's columns at the widths they were laid out at, so an `auto` column
/// sized by an item on one page is as wide on the next; the part that moves on drops the rows
/// above the cut and counts its explicit row lines from the first row it holds, and the part that
/// stays drops the explicit rows below it. Every line is written from the start, as a negative
/// line counts from an end the cut moves. Auto-placed items keep their order, and so their place.
pub(super) fn split(staying: &mut Node, rest: &mut Node, cut: GridCut) {
    let Some(tracks) = staying.grid_tracks.clone() else { return };
    let style = staying.style.grid.clone().unwrap_or_default();
    let (explicit_columns, explicit_rows) = (style.columns.len(), style.rows.len());

    // The rows wholly above the cut, which the rest drops, and those the part that stays
    // reaches into, which it keeps. Rows are counted from the first, implicit ones included.
    let above = tracks.rows.iter().take_while(|(_, end)| *end <= cut.band_top + SLACK).count();
    let kept_end = cut.kept_bottom.unwrap_or(f32::INFINITY);
    let reached = tracks.rows.iter().take_while(|(start, _)| *start < kept_end - SLACK).count();
    // The rest's explicit grid starts at the first row it holds, or where it started.
    let dropped = above.saturating_sub(tracks.leading_rows);
    let kept_rows = reached.saturating_sub(tracks.leading_rows).min(explicit_rows);
    let rest_rows = explicit_rows - dropped.min(explicit_rows);

    // Every column becomes explicit, at the width it was laid out at.
    let columns: Vec<Track> = tracks.columns.iter().map(|width| Track::Points(*width)).collect();
    let column =
        |place| moved(place, explicit_columns, tracks.leading_columns as i32, columns.len());

    let mut kept = (*style).clone();
    kept.columns.clone_from(&columns);
    kept.rows.truncate(kept_rows);
    staying.style.grid = Some(Rc::new(kept));
    if let Some(bottom) = cut.kept_bottom {
        // Ends where its last row does: a taller grid would stretch its `auto` rows.
        staying.style.height = Some(Length::Points(bottom));
        // Its least height, used up over the pages, does not stretch them either.
        if staying.style.split_min_height {
            staying.style.min_height = None;
        }
    }
    for child in &mut staying.children {
        renumber(child, &column, &|place| moved(place, explicit_rows, 0, kept_rows));
    }

    let mut moving = (*style).clone();
    moving.rows.drain(..dropped.min(explicit_rows));
    moving.columns = columns.clone();
    rest.style.grid = Some(Rc::new(moving));
    let shift = -(dropped as i32);
    for child in &mut rest.children {
        renumber(child, &column, &|place| moved(place, explicit_rows, shift, rest_rows));
    }
}

/// A line of a grid of `explicit` tracks, moved `shift` tracks, as a grid of `explicit_after`
/// tracks writes it: from the start, or from the end when it lies before the explicit grid.
fn moved(place: GridPlace, explicit: usize, shift: i32, explicit_after: usize) -> GridPlace {
    let GridPlace::Line(line) = place else { return place };
    let line = i32::from(line);
    // Lines counted from 0 at the explicit grid's start, as Taffy's "origin zero" counts them.
    let origin_zero = if line > 0 { line - 1 } else { explicit as i32 + 1 + line } + shift;
    let line =
        if origin_zero >= 0 { origin_zero + 1 } else { origin_zero - explicit_after as i32 - 1 };

    GridPlace::Line(line.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16)
}

/// Writes a grid item's lines as `column` and `row` move them.
fn renumber(
    child: &mut Node,
    column: &impl Fn(GridPlace) -> GridPlace,
    row: &impl Fn(GridPlace) -> GridPlace,
) {
    let Some(grid) = &child.style.grid else { return };
    let pair = |place: Option<(GridPlace, GridPlace)>, map: &dyn Fn(GridPlace) -> GridPlace| {
        place.map(|(start, end)| (map(start), map(end)))
    };
    let (columns, rows) = (pair(grid.column, column), pair(grid.row, row));

    if columns != grid.column || rows != grid.row {
        let grid = Rc::make_mut(child.style.grid.as_mut().expect("a grid style"));
        grid.column = columns;
        grid.row = rows;
    }
}
