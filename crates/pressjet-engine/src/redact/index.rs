//! Resolve searchable glyphs and image paint occurrences in the renderer's coordinate system.

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use hayro::hayro_interpret::font::{Glyph, GlyphRun};
use hayro::hayro_interpret::hayro_cmap::{BfString, WritingMode};
use hayro::hayro_interpret::kurbo::{Affine, BezPath, Point, Rect, Shape, Vec2};
use hayro::hayro_interpret::{
    BlendMode, ClipPath, Context, Device, DrawMode, DrawProps, Image, ImageDrawProps,
    InterpreterCache, InterpreterSettings, Paint, SoftMask, TransformExt, interpret_page,
};
use hayro::hayro_syntax::{object::Dict, page::Page};
use regex::Regex;
use unicode_bidi::{BidiClass, bidi_class};
use unicode_normalization::{UnicodeNormalization, char::canonical_combining_class};

use super::{
    MAX_RECTS, PageSize, RedactionError, RedactionRegion, RedactionReviewReason as Reason, Result,
};

const MAX_TEXT_BYTES: usize = 512 * 1024;
const MAX_IMAGES: usize = 1024;

#[derive(Default)]
pub(super) struct PageIndex {
    text: String,
    spans: Vec<Span>,
    pub images: Vec<Rect>,
    pub review: BTreeSet<Reason>,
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
}

pub(super) fn scan<'a>(
    page: &Page<'a>,
    size: PageSize,
    cache: &InterpreterCache<'a>,
    text: bool,
    images: bool,
    glyph_budget: &mut usize,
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
    };
    let mut context = Context::new(transform, bounds, cache, page.xref(), settings);
    interpret_page(page, &mut context, &mut scanner);
    if scanner.exhausted {
        return Err(RedactionError::LimitExceeded);
    }
    if warning.load(Ordering::Relaxed) {
        scanner.result.review.insert(Reason::IncompleteInterpretation);
    }
    if text && scanner.result.text.trim().is_empty() {
        scanner.result.review.insert(Reason::NoSearchableText);
    }
    Ok(scanner.result)
}

impl Scanner<'_> {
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
        let key = outline.identifier().cache_key();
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
    fn draw_path(&mut self, _: &BezPath, props: DrawProps<'a>, _: &DrawMode) {
        self.unsearchable_paint(&props.paint, props.soft_mask.is_some());
    }

    fn draw_glyph_run(&mut self, run: &GlyphRun<'_, 'a>, props: DrawProps<'a>, mode: &DrawMode) {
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

    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn pop_clip(&mut self) {}

    fn push_transparency_group(&mut self, _: f32, mask: Option<SoftMask<'a>>, _: BlendMode) {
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
