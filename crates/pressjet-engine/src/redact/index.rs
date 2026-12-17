//! Resolve searchable glyphs and image paint occurrences in the renderer's coordinate system.

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use hayro::hayro_interpret::font::{Glyph, GlyphRun};
use hayro::hayro_interpret::hayro_cmap::{BfString, WritingMode};
use hayro::hayro_interpret::kurbo::{Affine, BezPath, PathEl, Point, Rect, Shape, Vec2};
use hayro::hayro_interpret::{
    BlendMode, ClipPath, Context, Device, DrawMode, DrawProps, Image, ImageDrawProps,
    InterpreterCache, InterpreterSettings, Paint, SoftMask, TransformExt, interpret_page,
};
use hayro::hayro_syntax::{object::Dict, page::Page};
use regex::Regex;
use unicode_bidi::{BidiClass, bidi_class};
use unicode_normalization::{UnicodeNormalization, char::canonical_combining_class};

use super::{
    Deadline, MAX_RECTS, PageSize, RedactionError, RedactionRegion,
    RedactionReviewReason as Reason, Result,
};

const MAX_TEXT_BYTES: usize = 512 * 1024;
const MAX_IMAGES: usize = 1024;
/// Glyph-like shapes kept per page. A page with more is treated as possibly drawing text.
const MAX_SHAPES: usize = 65_536;
/// Glyph-like shapes (filled, stroked or used as a clip) in text rows, without searchable text
/// under them, beyond which a page requires review. Calibrated on the redaction fixtures and the
/// repository's PDF corpus, where no page has more than 6.
pub(super) const OUTLINED_TEXT_SHAPES: usize = 40;
/// Device callbacks between two reads of the clock.
const DEADLINE_STRIDE: u32 = 256;
/// The side of a cell of the searchable-text coverage grid, in points.
const CELL: f64 = 2.0;

#[derive(Default)]
pub(super) struct PageIndex {
    text: String,
    spans: Vec<Span>,
    pub images: Vec<Rect>,
    pub review: BTreeSet<Reason>,
    /// Glyph-sized shapes, filled, stroked or used as a clip, with no searchable text under them.
    pub loose_shapes: usize,
}

struct Span {
    start: usize,
    end: usize,
    line: usize,
    ink: Option<Rect>,
}

struct Position {
    origin: Point,
    direction: Vec2,
    line_height: f64,
    start_advance: f64,
}

struct Scanner<'a> {
    result: PageIndex,
    outlines: HashMap<u128, Option<Rect>>,
    bounds: Rect,
    text: bool,
    images: bool,
    last: Option<Position>,
    line: usize,
    remaining: &'a mut usize,
    exhausted: bool,
    /// The bounds of glyph-like subpaths.
    contours: Vec<Rect>,
    too_many_contours: bool,
    deadline: &'a Deadline,
    calls: u32,
    timed_out: bool,
}

pub(super) fn scan<'a>(
    page: &Page<'a>,
    size: PageSize,
    cache: &InterpreterCache<'a>,
    text: bool,
    images: bool,
    glyph_budget: &mut usize,
    deadline: &Deadline,
) -> Result<PageIndex> {
    let warning = Arc::new(AtomicBool::new(false));
    let signal = warning.clone();
    let settings = InterpreterSettings {
        warning_sink: Arc::new(move |_| signal.store(true, Ordering::Relaxed)),
        ..InterpreterSettings::default()
    };
    let bounds = size.bounds();
    let transform = Affine::scale(size.unit) * page.initial_transform(true).to_kurbo();
    let mut scanner = Scanner {
        result: PageIndex::default(),
        outlines: HashMap::new(),
        bounds,
        text,
        images,
        last: None,
        line: 0,
        remaining: glyph_budget,
        exhausted: false,
        contours: Vec::new(),
        too_many_contours: false,
        deadline,
        calls: 0,
        timed_out: false,
    };
    let mut context = Context::new(transform, bounds, cache, page.xref(), settings);
    interpret_page(page, &mut context, &mut scanner);
    if scanner.timed_out || deadline.passed() {
        return Err(RedactionError::TimeLimitExceeded);
    }
    if scanner.exhausted {
        return Err(RedactionError::LimitExceeded);
    }
    if warning.load(Ordering::Relaxed) {
        scanner.result.review.insert(Reason::IncompleteInterpretation);
    }
    if text && scanner.result.text.trim().is_empty() {
        scanner.result.review.insert(Reason::NoSearchableText);
    }
    if text {
        scanner.classify_contours();
    }
    Ok(scanner.result)
}

/// Whether a subpath has the size and kind of a glyph: at most an inch tall and three times as
/// wide as tall, and with a curve or a slanted edge. Rules, borders, table cells, bars, barcodes
/// and the modules of 2D codes are drawn with axis-aligned edges only.
/// A slanted edge, ignoring the rounding of nearly straight ones.
fn slanted(from: Point, to: Point) -> bool {
    let step = to - from;
    step.x.abs().min(step.y.abs()) > step.hypot() * 0.02
}

/// A curve's control point off the straight line between its ends. A curve whose control points
/// lie on that line, as some writers draw the sides of a rectangle, is a straight edge.
fn bends(from: Point, control: Point, to: Point) -> bool {
    let (chord, offset) = (to - from, control - from);
    let length = chord.hypot();
    if length <= f64::EPSILON {
        return offset.hypot() > f64::EPSILON;
    }
    (chord.x * offset.y - chord.y * offset.x).abs() / length > length * 0.02
}

fn glyph_like(bounds: Rect, curved: bool) -> bool {
    let (width, height) = (bounds.width(), bounds.height());
    curved && (2.0..=72.0).contains(&height) && (0.2..=3.0 * height).contains(&width)
}

/// Shapes that sit in rows the way glyphs do: overlapping vertically, of a similar height, with
/// gaps narrower than their height, three or more in a run.
fn shapes_in_text_rows(mut shapes: Vec<Rect>) -> usize {
    shapes.sort_by(|a, b| a.y0.total_cmp(&b.y0));
    let mut total = 0;
    let mut row: Vec<Rect> = Vec::new();
    let count_row = |row: &mut Vec<Rect>| {
        let Some(height) = row.first().map(Rect::height) else { return 0 };
        row.sort_by(|a, b| a.x0.total_cmp(&b.x0));
        let (mut counted, mut run, mut right) = (0, 0, f64::NEG_INFINITY);
        for shape in row.iter() {
            if shape.x0 - right <= height {
                run += 1;
            } else {
                counted += if run >= 3 { run } else { 0 };
                run = 1;
            }
            right = right.max(shape.x1);
        }
        counted += if run >= 3 { run } else { 0 };
        row.clear();
        counted
    };
    for shape in shapes {
        let joins = row.first().is_some_and(|anchor| {
            shape.y0 <= anchor.y0 + anchor.height() * 0.5
                && shape.height() <= anchor.height() * 2.5
                && shape.height() >= anchor.height() * 0.15
        });
        if !joins {
            total += count_row(&mut row);
        }
        row.push(shape);
    }
    total + count_row(&mut row)
}

impl Scanner<'_> {
    /// Reads the clock every few callbacks. Interpretation cannot be stopped from a device, so
    /// once the deadline passes the remaining callbacks do no work.
    fn out_of_time(&mut self) -> bool {
        if !self.timed_out {
            self.calls = self.calls.wrapping_add(1);
            self.timed_out = self.calls.is_multiple_of(DEADLINE_STRIDE) && self.deadline.passed();
        }
        self.timed_out
    }

    /// Keeps the glyph-like subpaths of a path; `inflate` is half a stroke's width on the page.
    fn collect_contours(&mut self, path: &BezPath, transform: Affine, inflate: f64) {
        let mut start = None::<Point>;
        let mut bounds = Rect::new(0.0, 0.0, 0.0, 0.0);
        let mut curved = false;
        let mut last = Point::ORIGIN;
        let finish = |bounds: Rect, curved: bool, scanner: &mut Self| {
            let bounds = transform
                .transform_rect_bbox(bounds)
                .inflate(inflate, inflate)
                .intersect(scanner.bounds);
            if bounds.is_finite() && glyph_like(bounds, curved) {
                if scanner.contours.len() < MAX_SHAPES {
                    scanner.contours.push(bounds);
                } else {
                    scanner.too_many_contours = true;
                }
            }
        };
        for element in path.elements() {
            let point = match *element {
                PathEl::MoveTo(point) => {
                    if start.is_some() {
                        finish(bounds, curved, self);
                    }
                    start = Some(point);
                    bounds = Rect::from_points(point, point);
                    curved = false;
                    last = point;
                    continue;
                }
                PathEl::LineTo(point) => {
                    curved |= slanted(last, point);
                    point
                }
                PathEl::QuadTo(control, point) => {
                    curved |= bends(last, control, point) || slanted(last, point);
                    bounds = bounds.union_pt(control);
                    point
                }
                PathEl::CurveTo(first, second, point) => {
                    curved |= bends(last, first, point)
                        || bends(last, second, point)
                        || slanted(last, point);
                    bounds = bounds.union_pt(first).union_pt(second);
                    point
                }
                PathEl::ClosePath => continue,
            };
            if start.is_none() {
                start = Some(last);
                bounds = Rect::from_points(last, last);
            }
            bounds = bounds.union_pt(point);
            last = point;
        }
        if start.is_some() {
            finish(bounds, curved, self);
        }
    }

    /// Counts the glyph-like shapes that searchable text does not cover, and flags the page when
    /// enough of them sit in text rows.
    fn classify_contours(&mut self) {
        if self.contours.is_empty() && !self.too_many_contours {
            return;
        }
        // Searchable ink as a grid of cells, built with a 2D difference array: each ink box
        // costs four updates and one prefix-sum pass covers the grid.
        let columns = (self.bounds.width() / CELL).ceil() as usize + 1;
        let rows = (self.bounds.height() / CELL).ceil() as usize + 1;
        let cell = |x: f64, y: f64| {
            (
                (x / CELL).floor().clamp(0.0, (columns - 1) as f64) as usize,
                (y / CELL).floor().clamp(0.0, (rows - 1) as f64) as usize,
            )
        };
        let width = columns + 1;
        let mut coverage = vec![0i32; width * (rows + 1)];
        for ink in self.result.spans.iter().filter_map(|span| span.ink) {
            let ((left, top), (right, bottom)) = (cell(ink.x0, ink.y0), cell(ink.x1, ink.y1));
            coverage[top * width + left] += 1;
            coverage[top * width + right + 1] -= 1;
            coverage[(bottom + 1) * width + left] -= 1;
            coverage[(bottom + 1) * width + right + 1] += 1;
        }
        for row in 0..=rows {
            for column in 1..width {
                coverage[row * width + column] += coverage[row * width + column - 1];
            }
        }
        for row in 1..=rows {
            for column in 0..width {
                coverage[row * width + column] += coverage[(row - 1) * width + column];
            }
        }
        let loose: Vec<Rect> = self
            .contours
            .iter()
            .filter(|contour| {
                let (x, y) = cell(contour.center().x, contour.center().y);
                coverage[y * width + x] <= 0
            })
            .copied()
            .collect();
        self.result.loose_shapes = loose.len();
        if self.too_many_contours || shapes_in_text_rows(loose) > OUTLINED_TEXT_SHAPES {
            self.result.review.insert(Reason::VectorTextPossible);
        }
    }

    fn unsearchable_paint(&mut self, paint: &Paint<'_>, mask: bool) {
        if (self.text || self.images) && (mask || matches!(paint, Paint::Pattern(_))) {
            self.result.review.insert(Reason::IncompleteInterpretation);
        }
    }

    fn break_line(&mut self) {
        if !self.result.text.is_empty() && !self.result.text.ends_with('\n') {
            self.result.text.push('\n');
            self.line += 1;
        }
        self.last = None;
    }

    fn break_unknown_text(&mut self) {
        self.break_line();
        self.result.text.push('�');
        self.break_line();
    }

    fn place(&mut self, position: Position, token: &str, ink: Option<Rect>) {
        let continuation = token.chars().next().is_some_and(|c| canonical_combining_class(c) != 0);
        if !continuation && let Some(last) = &self.last {
            let offset = position.origin - last.origin;
            let across = offset.cross(last.direction).abs();
            let along = offset.dot(last.direction);
            let close = across <= last.line_height.max(position.line_height) * 0.28;
            let same_direction = position.direction.dot(last.direction) >= 0.95;
            if !same_direction || !close || along < -last.line_height * 0.4 {
                if !same_direction || (close && along < -last.line_height * 0.4) {
                    self.result.review.insert(Reason::AmbiguousTextOrder);
                }
                self.break_line();
            } else if along - last.start_advance > last.line_height * 0.22
                && !self.result.text.ends_with(char::is_whitespace)
                && !token.starts_with(char::is_whitespace)
            {
                self.result.text.push(' ');
            }
        }

        let value = &mut self.result.text;
        if continuation
            && let Some(previous) = self.result.spans.last_mut()
            && previous.end == value.len()
            && previous.line == self.line
        {
            let combined =
                value[previous.start..].chars().chain(token.chars()).nfkc().collect::<String>();
            value.truncate(previous.start);
            value.push_str(&combined);
            previous.end = value.len();
            previous.ink = match (previous.ink, ink) {
                (Some(first), Some(second)) => Some(first.union(second)),
                (first, second) => first.or(second),
            };
        } else {
            let start = value.len();
            for character in token.nfkc() {
                if character.is_whitespace() {
                    if !value.ends_with(char::is_whitespace) {
                        value.push(' ');
                    }
                } else {
                    value.push(character);
                }
            }
            if value.len() > start {
                self.result.spans.push(Span { start, end: value.len(), line: self.line, ink });
            }
        }
        self.last = Some(position);
        self.exhausted |= value.len() > MAX_TEXT_BYTES;
    }

    fn collect_outline(
        &mut self,
        glyph: &hayro::hayro_interpret::font::PositionedGlyph<'_>,
        transform: Affine,
        padding: f64,
    ) {
        let Glyph::Outline(outline) = &**glyph else {
            self.result.review.insert(Reason::IncompleteInterpretation);
            self.break_unknown_text();
            return;
        };
        let transform = transform * glyph.transform();
        let origin = transform * Point::ORIGIN;
        let baseline = transform * Point::new(1000.0, 0.0) - origin;
        let line_height = (transform * Point::new(0.0, 1000.0) - origin).hypot();
        let em = baseline.hypot();
        if !em.is_finite() || !line_height.is_finite() || em <= 0.0 || line_height <= 0.0 {
            self.result.review.insert(Reason::AmbiguousTextOrder);
            self.break_unknown_text();
            return;
        }
        let key = outline.identifier().glyph_key();
        let glyph_bounds = self.outlines.get(&key).copied().unwrap_or_else(|| {
            let path = outline.outline();
            let bounds = (!path.elements().is_empty()).then(|| path.bounding_box());
            if self.outlines.len() < 4096 {
                self.outlines.insert(key, bounds);
            }
            bounds
        });
        let mut ink = None;
        if let Some(glyph_bounds) = glyph_bounds {
            let bounds = transform.transform_rect_bbox(glyph_bounds).inflate(padding, padding);
            if !bounds.is_finite() {
                self.result.review.insert(Reason::IncompleteInterpretation);
                return;
            }
            let clipped = bounds.intersect(self.bounds);
            if clipped.area() <= 0.0 {
                return;
            }
            ink = Some(clipped);
        }
        let token = match glyph.as_unicode() {
            Some(BfString::Char(character)) => character.to_string(),
            Some(BfString::String(text)) => text,
            None => {
                self.result.review.insert(Reason::UnmappedText);
                self.break_unknown_text();
                return;
            }
        };
        if token.chars().any(|c| matches!(bidi_class(c), BidiClass::R | BidiClass::AL)) {
            self.result.review.insert(Reason::AmbiguousTextOrder);
        }
        if token.is_empty() || (ink.is_none() && !token.chars().all(char::is_whitespace)) {
            self.result.review.insert(Reason::UnmappedText);
            self.break_unknown_text();
            return;
        }
        let advance = f64::from(outline.advance_width().unwrap_or(500.0)) * em / 1000.0;
        self.place(
            Position { origin, direction: baseline / em, line_height, start_advance: advance },
            &token,
            ink,
        );
    }
}

impl<'a> Device<'a> for Scanner<'_> {
    fn draw_path(&mut self, path: &BezPath, props: DrawProps<'a>, mode: &DrawMode) {
        if self.out_of_time() {
            return;
        }
        self.unsearchable_paint(&props.paint, props.soft_mask.is_some());
        if self.text && !matches!(mode, DrawMode::Invisible) {
            let [a, b, c, d, _, _] = props.transform.as_coeffs();
            let half = match mode {
                DrawMode::Stroke(stroke) | DrawMode::FillAndStroke(_, stroke) => {
                    f64::from(stroke.line_width.abs()) / 2.0 * a.hypot(c).max(b.hypot(d))
                }
                _ => 0.0,
            };
            self.collect_contours(path, props.transform, half);
        }
    }

    fn draw_glyph_run(&mut self, run: &GlyphRun<'_, 'a>, props: DrawProps<'a>, mode: &DrawMode) {
        if self.out_of_time() {
            return;
        }
        self.unsearchable_paint(&props.paint, props.soft_mask.is_some());
        if !self.text || self.exhausted || matches!(mode, DrawMode::Invisible) {
            return;
        }
        if run.writing_mode() == WritingMode::Vertical {
            self.result.review.insert(Reason::AmbiguousTextOrder);
            self.break_line();
            return;
        }
        let Some(remaining) = self.remaining.checked_sub(run.glyphs().len()) else {
            self.exhausted = true;
            return;
        };
        *self.remaining = remaining;
        let [a, b, c, d, _, _] = props.transform.as_coeffs();
        let stroke = match mode {
            DrawMode::Stroke(stroke) | DrawMode::FillAndStroke(_, stroke) => {
                f64::from(stroke.line_width.abs() * stroke.miter_limit.max(1.0)) / 2.0
                    * a.hypot(c).max(b.hypot(d))
            }
            _ => 0.0,
        };
        // The rasterizer can hint glyphs and cover neighboring antialiased pixels.
        for glyph in run.glyphs() {
            self.collect_outline(glyph, props.transform, 1.0 + stroke);
            if self.exhausted {
                break;
            }
        }
    }

    fn draw_image(&mut self, image: Image<'a, '_>, props: ImageDrawProps<'a>) {
        if self.out_of_time() {
            return;
        }
        let local = Rect::new(0.0, 0.0, f64::from(image.width()), f64::from(image.height()));
        let bounds =
            props.transform.transform_rect_bbox(local).inflate(0.75, 0.75).intersect(self.bounds);
        if !bounds.is_finite() {
            self.result.review.insert(Reason::IncompleteInterpretation);
            return;
        }
        if bounds.area() <= 0.0 {
            return;
        }
        if self.text {
            self.result.review.insert(Reason::RasterTextPossible);
        }
        if self.images {
            if self.result.images.len() >= MAX_IMAGES {
                self.exhausted = true;
            } else {
                self.result.images.push(bounds);
            }
        }
    }

    /// Outlines used as a clip show their shape wherever a fill passes through them.
    fn push_clip_path(&mut self, clip: &ClipPath) {
        if self.text && !self.out_of_time() {
            self.collect_contours(&clip.path, Affine::IDENTITY, 0.0);
        }
    }
    fn pop_clip(&mut self) {}

    fn push_transparency_group(
        &mut self,
        _: f32,
        mask: Option<SoftMask<'a>>,
        _: BlendMode,
        _: bool,
        _: bool,
    ) {
        if mask.is_some() && (self.text || self.images) {
            self.result.review.insert(Reason::IncompleteInterpretation);
        }
    }
    fn pop_transparency_group(&mut self) {}

    fn begin_marked_content(&mut self, _: &[u8], properties: Option<&Dict<'_>>) {
        if self.text && properties.is_some_and(|properties| properties.contains_key(b"ActualText"))
        {
            self.result.review.insert(Reason::AlternateText);
        }
    }
}

impl PageIndex {
    pub(super) fn select(
        &self,
        pattern: &Regex,
        page: usize,
        regions: &mut Vec<RedactionRegion>,
    ) -> Result<()> {
        for (count, found) in pattern.find_iter(&self.text).enumerate() {
            if found.is_empty() {
                return Err(RedactionError::InvalidPattern);
            }
            if count == MAX_RECTS {
                return Err(RedactionError::LimitExceeded);
            }
            let first = self.spans.partition_point(|span| span.end <= found.start());
            let mut current: Option<(usize, Rect)> = None;
            for span in self.spans[first..].iter().take_while(|span| span.start < found.end()) {
                let Some(ink) = span.ink else { continue };
                if let Some((line, bounds)) = current {
                    if line == span.line {
                        current = Some((line, bounds.union(ink)));
                        continue;
                    }
                    regions.push(RedactionRegion::from_bounds(page, bounds));
                }
                current = Some((span.line, ink));
            }
            if let Some((_, bounds)) = current {
                regions.push(RedactionRegion::from_bounds(page, bounds));
            }
            if regions.len() > MAX_RECTS {
                return Err(RedactionError::LimitExceeded);
            }
        }
        Ok(())
    }
}
