//! Text shaping and line breaking.
//!
//! A text block is shaped once with HarfRust; breaking it into lines for a given width is then a
//! walk over the shaped glyphs. Lines break at Unicode line-break opportunities and soft hyphens,
//! and with `hyphens: "auto"` also at syllables; first fit unless `textWrap` asks for total-fit or
//! balanced lines, and a word wider than the line breaks between its characters. The tallest run
//! sets the line height, and the baseline sits half the leading and one ascent below the top, as
//! in CSS.

use std::borrow::Cow;
use std::ops::Range;
use std::rc::Rc;

use unicode_bidi::{BidiClass, BidiInfo, Level, bidi_class};
use unicode_linebreak::{BreakOpportunity, linebreaks};

use crate::fonts::{FaceId, Feature, fonts};
use crate::layout::float::{self, Band};
use crate::layout::hyphenate::{self, Hyphenation};
use crate::layout::linebreak::{Chosen, Opportunity, greedy, optimal};
use crate::layout::style::{Color, Hyphens, TextAlign, TextOverflow, TextWrap};

/// A stretch of text with one appearance.
#[derive(Clone, Debug, PartialEq)]
pub struct Span {
    pub text: String,
    pub(crate) generated: Option<Rc<super::paged::GeneratedSpan>>,
    pub face: FaceId,
    /// Drawn slanted because the family has no italic face.
    pub slanted: bool,
    /// The weight the style asked for, which the face may only approximate.
    pub requested_weight: f32,
    pub size: f32,
    pub color: Color,
    /// Overrides the color alpha when present.
    pub opacity: Option<f32>,
    /// Left out of the page: `visibility: hidden`.
    pub hidden: bool,
    /// Whether a word wider than the line is broken to fit, or left whole to overflow.
    pub break_words: bool,
    /// Lines do not break at the spaces of this span: `white-space: nowrap`.
    pub no_wrap: bool,
    /// Extra advance of each word separator, in points.
    pub word_spacing: f32,
    /// How far the glyphs sit above the line's baseline, in points; negative is below.
    pub baseline_shift: f32,
    pub vertical_align: super::style::VerticalAlign,
    pub align_last: Option<TextAlign>,
    pub word_break: crate::layout::style::WordBreak,
    pub paragraph_rtl: Option<bool>,
    pub letter_spacing: f32,
    pub tab_size: crate::layout::style::TabSize,
    pub line_height: Option<f32>,
    pub background: Option<Color>,
    pub decoration: Decoration,
    pub href: Option<Rc<str>>,
    pub lang: Option<Rc<str>>,
    pub hyphens: Hyphens,
    /// The language and exceptions automatic hyphenation follows; absent when `hyphens` is
    /// manual or no language applies to the text.
    pub(crate) hyphenation: Option<Rc<Hyphenation>>,
    /// OpenType features the span's text is shaped with, sorted by tag; `None` for none.
    pub features: Option<Rc<[Feature]>>,
    /// Lines of this span take its face's ascent, descent and gap rounded to whole CSS pixels,
    /// as Chromium does: the document's `lineMetrics: "pixel"`.
    pub pixel_metrics: bool,
    /// Explicit CSS hyphenation modes share the same measurement grid in print.
    pub(crate) print_hyphens: bool,
}

impl Span {
    /// Keep shaping and PDF cursor corrections on the same advance grid.
    /// A dictionary-free auto run still has a language and shaping context.
    pub(super) fn layout_unit_advances(&self) -> bool {
        self.pixel_metrics
            && (self.letter_spacing != 0.
                || self.print_hyphens
                || (self.hyphens == Hyphens::Manual && self.hyphenation.is_some()))
    }

    /// At an exact layout size the PDF's native advances already
    /// preserve the spacing of an untracked run.
    pub(super) fn correct_pdf_advances(&self) -> bool {
        self.layout_unit_advances()
            && (self.letter_spacing != 0. || (self.size * 64. / 0.75).fract() != 0.)
    }

    /// The span as the first line of its text shows it: the properties `over` sets, from a
    /// `::first-line` style, in place of its own.
    pub(crate) fn on_first_line(&self, over: &crate::layout::style::Style) -> Span {
        let mut span = self.clone();
        let fonts = fonts();
        let (family, _, italic) = fonts.face_style(self.face);
        let italic = italic || self.slanted;
        if over.font_family.is_some() || over.font_weight.is_some() || over.italic.is_some() {
            let weight = over.font_weight.unwrap_or(self.requested_weight);
            let (face, slanted) = fonts.resolve(
                over.font_family.unwrap_or(family),
                weight,
                over.italic.unwrap_or(italic),
            );
            (span.face, span.slanted, span.requested_weight) = (face, slanted, weight);
        }
        if let Some(size) = over.font_size {
            // A line height set as a multiple keeps its ratio to the size.
            span.line_height = over
                .line_height
                .and_then(|height| height.points(size))
                .or_else(|| self.line_height.map(|height| height * size / self.size));
            span.size = size;
        } else if let Some(height) = over.line_height {
            span.line_height = height.points(self.size);
        }
        if let Some(color) = over.color {
            span.color = color;
        }
        if let Some(decoration) = over.decoration {
            span.decoration = decoration;
        }
        if let Some(spacing) = over.letter_spacing {
            span.letter_spacing = spacing;
        }
        if let Some(spacing) = over.word_spacing {
            span.word_spacing = spacing;
        }
        if over.background.is_some() {
            span.background = over.background;
        }
        span
    }

    pub(super) fn is_leader(&self) -> bool {
        matches!(self.generated.as_deref(), Some(super::paged::GeneratedSpan::Leader))
    }
}

/// Lines drawn with the text, as CSS `text-decoration-line`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Decoration {
    pub underline: bool,
    pub line_through: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct Glyph {
    pub id: u16,
    /// Advance and offsets in points, letter spacing included in the advance.
    pub advance: f32,
    pub x_offset: f32,
    pub y_offset: f32,
    /// The byte range of the source text this glyph stands for.
    pub start: u32,
    pub end: u32,
    pub whitespace: bool,
    /// A no-break space: it is a space to justification, but ink to the end of a line, where
    /// it stays, as CSS keeps it.
    pub no_break: bool,
    pub discretionary: bool,
    /// An inserted HTML break prints a visible hyphen without changing the
    /// source ranges used for wrapping or an author's explicit soft hyphen.
    pub automatic_hyphen: bool,
    /// Stands for a control or bidi formatting character: painted as a space, with no advance.
    pub control: bool,
    unsafe_to_break: bool,
}

impl Glyph {
    pub(super) fn advance_at(&self, pen: f32) -> f32 {
        if !self.control || self.advance <= 0. {
            return self.advance;
        }
        let gap = self.advance - pen.rem_euclid(self.advance);
        if gap < self.x_offset { gap + self.advance } else { gap }
    }

    /// Whether the glyph hangs past the end of a line, left out of its width: a space other
    /// than a no-break one.
    pub(crate) fn hangs(&self) -> bool {
        self.whitespace && !self.no_break
    }
}

// Paragraphs keep every glyph: the flags must fit in the padding of the numeric fields.
const _: () = assert!(std::mem::size_of::<Glyph>() == 28);

/// Consecutive glyphs of one span set in one face.
#[derive(Clone, Debug)]
pub struct Run {
    pub span: usize,
    pub face: FaceId,
    pub glyphs: Range<usize>,
    pub level: Level,
}

pub struct Shaped {
    pub text: String,
    pub spans: Vec<Span>,
    pub glyphs: Vec<Glyph>,
    pub runs: Vec<Run>,
    breaks: Vec<Opportunity>,
    paragraphs: Vec<unicode_bidi::ParagraphInfo>,
    has_leaders: bool,
}

#[derive(Clone, Debug)]
pub struct Line {
    pub glyphs: Range<usize>,
    /// Line-specific glyphs when paragraph context crossed a chosen break.
    reshaped: Option<Rc<LineShape>>,
    /// Position inside the text box; `x` already includes the alignment.
    pub x: f32,
    pub y: f32,
    /// The advance without the whitespace that ends the line.
    pub width: f32,
    pub height: f32,
    pub ascent: f32,
    /// Extra advance given to each space when the line is justified.
    pub space_stretch: f32,
    pub(super) leader_fill: f32,
    /// Whether the line ends inside a word because the word alone is wider than the line.
    pub broken_word: bool,
    pub hyphen: bool,
    /// Whether the line is the last one kept of a text cut short by `maxLines`, so it stands
    /// for the text left out as well.
    pub clamped: bool,
    /// Whether the line ends with the ellipsis of a text cut short by `maxLines`.
    pub ellipsis: bool,
    /// The alignment `x` includes, so a line given an ellipsis can be aligned again.
    align: TextAlign,
    /// How far floats take the line in from both edges of its box together; the first line's
    /// indent is not part of it.
    pub(super) inset: f32,
}

struct LineShape {
    glyphs: Vec<Glyph>,
    runs: Vec<Run>,
    /// The text shaped as its first line shows it, whose spans the runs name, for a text with
    /// a `::first-line` style.
    styled: Option<Rc<Shaped>>,
    /// The text the glyphs of the last run stand for when that run is an ellipsis: its glyphs'
    /// byte ranges index this text, not the paragraph's.
    ellipsis: Option<&'static str>,
}

impl std::fmt::Debug for LineShape {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("LineShape")
            .field("glyphs", &self.glyphs)
            .field("runs", &self.runs)
            .field("styled", &self.styled.is_some())
            .field("ellipsis", &self.ellipsis)
            .finish()
    }
}

impl Line {
    pub(super) fn content<'a>(
        &'a self,
        paragraph: &'a Shaped,
    ) -> (&'a [Glyph], &'a [Run], Range<usize>) {
        self.reshaped.as_ref().map_or_else(
            || (paragraph.glyphs.as_slice(), paragraph.runs.as_slice(), self.glyphs.clone()),
            |shape| (shape.glyphs.as_slice(), shape.runs.as_slice(), 0..shape.glyphs.len()),
        )
    }

    /// How many glyphs the line has, and how many runs they are in.
    pub(super) fn drawn(&self, paragraph: &Shaped) -> (usize, usize) {
        let (_, runs, range) = self.content(paragraph);
        let first = runs.partition_point(|run| run.glyphs.end <= range.start);
        let end = runs.partition_point(|run| run.glyphs.start < range.end);

        (range.len(), end.saturating_sub(first))
    }

    /// The spans the line's runs name: the paragraph's, or, for a first line drawn in its
    /// `::first-line` style, those of the text shaped in that style.
    pub(super) fn spans<'a>(&'a self, paragraph: &'a Shaped) -> &'a [Span] {
        self.reshaped
            .as_ref()
            .and_then(|shape| shape.styled.as_deref())
            .map_or(&paragraph.spans, |styled| &styled.spans)
    }

    /// The first line of `styled`, the text shaped in its `::first-line` style, made the first
    /// line of the paragraph: it covers the paragraph's glyphs up to `end`, and draws its own.
    pub(super) fn first_of(line: &Line, styled: &Rc<Shaped>, end: usize) -> Line {
        let (glyphs, runs, range) = line.content(styled);
        let first = runs.partition_point(|run| run.glyphs.end <= range.start);
        let mut shape = LineShape {
            glyphs: glyphs[range.clone()].to_vec(),
            runs: Vec::new(),
            styled: Some(Rc::clone(styled)),
            ellipsis: None,
        };
        for run in &runs[first..] {
            let (start, stop) = (range.start.max(run.glyphs.start), range.end.min(run.glyphs.end));
            if start >= stop {
                break;
            }
            shape.runs.push(Run { glyphs: start - range.start..stop - range.start, ..run.clone() });
        }
        Line { glyphs: 0..end, reshaped: Some(Rc::new(shape)), ..line.clone() }
    }

    /// The text the ellipsis that ends the line draws: U+2026, or three periods in a face
    /// without it. Its glyphs are those of the last run of [`Line::content`].
    pub(super) fn ellipsis_text(&self) -> Option<&'static str> {
        self.reshaped.as_ref().and_then(|shape| shape.ellipsis)
    }
}

impl Shaped {
    pub fn new(spans: Vec<Span>) -> Shaped {
        let shaped = Self::shape(spans, &[]);
        let hyphens = shaped.automatic_hyphens();

        if hyphens.is_empty() {
            return shaped;
        }

        // Every break is safe to shape across, so shaping again with a soft hyphen at each gives
        // the same glyphs and adds the hyphen a line may end with.
        Self::shape(shaped.spans, &hyphens)
    }

    /// Where automatic hyphenation may break the words of the spans with `hyphens: "auto"`: the
    /// byte offsets of the text that start a cluster the shaper marks safe to break before.
    fn automatic_hyphens(&self) -> Vec<usize> {
        let mut offsets = Vec::new();
        let mut base = 0;

        for span in &self.spans {
            if let (Hyphens::Auto, Some(hyphenation)) = (span.hyphens, &span.hyphenation) {
                let points =
                    hyphenate::text_points(&span.text, &hyphenation.lang, &hyphenation.exceptions);

                for offset in points.into_iter().map(|point| base + point) {
                    let glyph =
                        self.glyphs.partition_point(|glyph| (glyph.start as usize) < offset);

                    if self.glyphs.get(glyph).is_some_and(|glyph| glyph.start as usize == offset)
                        && !self.unsafe_boundary(glyph)
                    {
                        offsets.push(offset);
                    }
                }
            }
            base += span.text.len();
        }

        offsets
    }

    /// Shapes the spans with a soft hyphen added at each of the `hyphens` byte offsets of their
    /// text, which are in increasing order.
    fn shape(spans: Vec<Span>, hyphens: &[usize]) -> Shaped {
        let fonts = fonts();
        let mut text = String::new();
        let mut glyphs = Vec::new();
        let mut runs = Vec::new();
        let mut base = 0usize;
        let mut written = 0usize;
        let mut pending = hyphens.iter().peekable();
        // The text of each span with its soft hyphens added; none (and no allocation) when
        // there are no hyphens to add, the common case, and the spans' own text is read.
        let hyphenated: Vec<Cow<'_, str>> = if hyphens.is_empty() {
            Vec::new()
        } else {
            spans
                .iter()
                .map(|span| {
                    let start = written;
                    written += span.text.len();
                    if pending.peek().is_none_or(|&&offset| offset >= written) {
                        return Cow::Borrowed(span.text.as_str());
                    }
                    let mut hyphenated = String::with_capacity(span.text.len() + 8);
                    let mut copied = 0;
                    while let Some(offset) = pending.next_if(|&&offset| offset < written) {
                        hyphenated.push_str(&span.text[copied..offset - start]);
                        hyphenated.push('\u{00ad}');
                        copied = offset - start;
                    }
                    hyphenated.push_str(&span.text[copied..]);
                    Cow::Owned(hyphenated)
                })
                .collect()
        };
        let source_of = |index: usize| {
            hyphenated.get(index).map_or(spans[index].text.as_str(), |text| text.as_ref())
        };

        for index in 0..spans.len() {
            text.push_str(source_of(index));
        }
        let direction = spans.first().and_then(|span| span.paragraph_rtl);
        let bidi = (direction == Some(true) || (!text.is_ascii() && text.chars().any(needs_bidi)))
            .then(|| {
                let base = direction.map(|rtl| if rtl { Level::rtl() } else { Level::ltr() });
                BidiInfo::new(&text, base)
            });
        let default = Level::ltr();
        let mut inserted = 0;

        for (index, span) in spans.iter().enumerate() {
            let source = source_of(index);
            let mut segment_start = 0;
            let mut current = None;
            let flush = |range: Range<usize>,
                         (face, level): (FaceId, Level),
                         glyphs: &mut Vec<Glyph>,
                         runs: &mut Vec<Run>| {
                if range.is_empty() {
                    return;
                }

                let first = glyphs.len();
                shape_segment(
                    &source[range.clone()],
                    base + range.start,
                    face,
                    span,
                    level,
                    level
                        .is_rtl()
                        .then(|| (&text[..base + range.start], &text[base + range.end..])),
                    glyphs,
                );
                runs.push(Run { span: index, face, glyphs: first..glyphs.len(), level });
            };

            for (offset, character) in source.char_indices() {
                let level = bidi.as_ref().map_or(default, |info| info.levels[base + offset]);

                if character == '\u{00ad}' {
                    if let Some(segment) = current.take() {
                        flush(segment_start..offset, segment, &mut glyphs, &mut runs);
                    }
                    segment_start = offset + character.len_utf8();
                    let first = glyphs.len();
                    let original = base + offset - inserted * character.len_utf8();
                    let automatic = hyphens.get(inserted) == Some(&original);
                    inserted += usize::from(automatic);
                    let visible = automatic && span.pixel_metrics;
                    let (face, mark) = if visible && fonts.face(span.face).covers('‐') {
                        (span.face, "‐")
                    } else {
                        (fonts.face_for(span.face, '-').unwrap_or(span.face), "-")
                    };
                    shape_segment(mark, base + offset, face, span, level, None, &mut glyphs);
                    glyphs[first].automatic_hyphen = visible;
                    glyphs[first].end = (base + segment_start) as u32;
                    glyphs[first].discretionary = true;
                    runs.push(Run { span: index, face, glyphs: first..glyphs.len(), level });
                    continue;
                }

                let face = if invisible_control(character) {
                    span.face
                } else if span.pixel_metrics {
                    fonts.print_face_for(span.face, character).unwrap_or(span.face)
                } else {
                    fonts.face_for(span.face, character).unwrap_or(span.face)
                };
                let next = (face, level);
                if let Some(segment) = current
                    && segment != next
                {
                    flush(segment_start..offset, segment, &mut glyphs, &mut runs);
                    segment_start = offset;
                }
                current = Some(next);
            }

            if let Some(segment) = current {
                flush(segment_start..source.len(), segment, &mut glyphs, &mut runs);
            }
            base += source.len();
        }

        if crate::inspect::is_on() {
            let mut last = None;

            for run in &runs {
                if last != Some(run.face) {
                    fonts.note_use(run.face);
                    last = Some(run.face);
                }
            }
        }

        // The bytes of the spans whose rules move the break opportunities.
        let mut rules = Vec::new();
        let mut start = 0;
        for (index, span) in spans.iter().enumerate() {
            let end = start + source_of(index).len();
            if span.no_wrap || span.word_break != crate::layout::style::WordBreak::Normal {
                rules.push(BreakRule {
                    bytes: start..end,
                    no_wrap: span.no_wrap,
                    word_break: span.word_break,
                });
            }
            start = end;
        }
        let breaks =
            find_breaks(&text, &glyphs, &rules, spans.iter().any(|span| span.pixel_metrics));
        let paragraphs = bidi.map_or_else(Vec::new, |info| info.paragraphs);

        let has_leaders = spans.iter().any(|span| span.is_leader());
        Shaped { text, spans, glyphs, runs, breaks, paragraphs, has_leaders }
    }

    /// The height and ascent of a line holding these glyphs.
    fn metrics(&self, glyphs: &Range<usize>) -> (f32, f32) {
        let fonts = fonts();
        let mut height = 0f32;
        let mut ascent = 0f32;
        // How far text raised or lowered off the baseline (`baselineShift`) reaches above and
        // below it, when the line holds any: the line grows to hold it, as CSS sizes a line box
        // around shifted inline boxes.
        let mut edge_height = 0_f32;
        let mut shifted: Option<(f32, f32)> = None;

        let anchor = if glyphs.is_empty() {
            glyphs.start.min(self.glyphs.len().saturating_sub(1))
        } else {
            glyphs.start
        };
        let first = self.runs.partition_point(|run| run.glyphs.end <= anchor);

        for run in &self.runs[first.min(self.runs.len().saturating_sub(1))..] {
            if run.glyphs.start >= glyphs.end.max(anchor + 1) {
                break;
            }

            let span = &self.spans[run.span];
            let face = fonts.face(run.face);
            let (line_height, above, face_ascent) = span.line_metrics(&face);
            if span.vertical_align != super::style::VerticalAlign::Baseline {
                edge_height = edge_height.max(line_height);
                continue;
            }
            if span.baseline_shift == 0.0 {
                height = height.max(line_height);
                ascent = ascent.max(above + face_ascent);
            } else {
                let top = above + face_ascent + span.baseline_shift;
                let bottom = line_height - top;
                shifted = Some(
                    shifted
                        .map_or((top, bottom), |(over, under)| (over.max(top), under.max(bottom))),
                );
            }
        }

        if let Some((over, under)) = shifted {
            let below = (height - ascent).max(under);
            ascent = ascent.max(over);
            height = ascent + below;
        }

        (height.max(edge_height), ascent)
    }

    /// Breaks the text into lines no wider than `width` and positions them.
    pub(crate) fn lines(&self, width: f32, align: TextAlign) -> Vec<Line> {
        self.lines_around(width, align, &[])
    }

    /// Breaks the text as `wrap` asks, each line beside the floats `bands` describe. Balancing
    /// around floats, an indented text, or one without a finite width is broken first fit.
    pub(super) fn lines_wrapped(
        &self,
        width: f32,
        align: TextAlign,
        wrap: TextWrap,
        bands: &[Band],
        indent: f32,
    ) -> Vec<Line> {
        let measured = width.is_finite()
            && width > 0.0
            && indent == 0.0
            && (!matches!(wrap, TextWrap::Pretty | TextWrap::Balance) || !self.text.contains('\t'));

        match wrap {
            TextWrap::Pretty if measured => {
                let mut planner = optimal::Planner::new(align == TextAlign::Justify);

                self.break_lines(width, align, bands, 0.0, |start, limit, next_break| {
                    planner.next(&self.glyphs, &self.breaks, start, limit, next_break)
                })
            }
            TextWrap::Balance if measured && bands.is_empty() => {
                let mut narrowed = None;

                self.break_lines(width, align, &[], 0.0, |start, limit, next_break| {
                    let limit = *narrowed.get_or_insert_with(|| {
                        optimal::balanced(&self.glyphs, &self.breaks, limit)
                    });

                    greedy::next(&self.glyphs, &self.breaks, start, limit, next_break)
                })
            }
            _ => self.break_lines(width, align, bands, indent, |start, limit, next_break| {
                greedy::next(&self.glyphs, &self.breaks, start, limit, next_break)
            }),
        }
    }

    /// Whether the span that glyph `index` belongs to lets a word too wide for its line break.
    fn breaks_words_at(&self, index: usize) -> bool {
        let run = self.runs.partition_point(|run| run.glyphs.end <= index);
        self.runs
            .get(run)
            .filter(|run| run.glyphs.contains(&index))
            .and_then(|run| self.spans.get(run.span))
            .is_none_or(|span| span.break_words)
    }

    /// Where the word starting at glyph `start` ends: at the next break opportunity that is
    /// not a hyphenation point, or at the end of the text.
    fn word_end(&self, start: usize) -> usize {
        self.breaks
            .iter()
            .skip(self.breaks.partition_point(|opportunity| opportunity.glyph <= start))
            .find(|opportunity| !opportunity.hyphen)
            .map_or(self.glyphs.len(), |opportunity| opportunity.glyph)
    }

    /// The width of the text up to the first place it may break at.
    pub(super) fn first_word_width(&self) -> f32 {
        line_width(&self.glyphs[..self.word_end(0)], false)
    }

    /// Breaks the text first fit into lines beside the floats `bands` describe.
    pub(super) fn lines_around(&self, width: f32, align: TextAlign, bands: &[Band]) -> Vec<Line> {
        self.break_lines(width, align, bands, 0.0, |start, limit, next_break| {
            greedy::next(&self.glyphs, &self.breaks, start, limit, next_break)
        })
    }

    /// Breaks the text into lines and positions them, asking `choose` where each line that
    /// starts at a glyph ends within a limit; `choose` keeps the index of the next break
    /// opportunity, as [`greedy::next`] does.
    fn break_lines(
        &self,
        width: f32,
        align: TextAlign,
        bands: &[Band],
        indent: f32,
        choose: impl FnMut(usize, f32, &mut usize) -> Chosen,
    ) -> Vec<Line> {
        self.break_lines_from(width, align, bands, indent, None, choose)
    }

    /// The lines of the text from glyph `from.0` on, the first at `from.1` down its box, as
    /// [`Shaped::break_lines`] breaks them: what follows a first line set apart.
    pub(super) fn lines_after(
        &self,
        width: f32,
        align: TextAlign,
        bands: &[Band],
        from: (usize, f32),
    ) -> Vec<Line> {
        self.break_lines_from(width, align, bands, 0.0, Some(from), |start, limit, next_break| {
            greedy::next(&self.glyphs, &self.breaks, start, limit, next_break)
        })
    }

    /// How many lines, up to `most`, the text from glyph `from` on takes at `width` beside no
    /// float: the count [`Shaped::lines_after`] gives with no bands, stopped at `most`.
    pub(super) fn count_lines_from(&self, width: f32, from: usize, most: usize) -> usize {
        if self.runs.is_empty() {
            return 0;
        }

        let mut start = from.min(self.glyphs.len());
        let mut next_break = self.breaks.partition_point(|opportunity| opportunity.glyph <= start);
        let mut choose = |start, limit, next_break: &mut usize| {
            greedy::next(&self.glyphs, &self.breaks, start, limit, next_break)
        };
        let mut count = 0;

        while start < self.glyphs.len() && count < most {
            (start, ..) = self.line_at(start, width + 0.01, &mut next_break, &mut choose);
            count += 1;
        }

        count
    }

    /// The line starting at glyph `start`, no wider than `limit` unless a word that may not be
    /// broken is: where it ends, its inked width, whether it ends inside a word (and whether
    /// its first word did not fit `limit`), whether it ends at a drawn hyphen, and its glyphs
    /// shaped again when context crossed its ends.
    #[allow(clippy::type_complexity)]
    fn line_at(
        &self,
        start: usize,
        limit: f32,
        next_break: &mut usize,
        choose: &mut impl FnMut(usize, f32, &mut usize) -> Chosen,
    ) -> (usize, f32, (bool, bool), bool, Option<LineShape>) {
        let Chosen { mut end, mut inked, mut broken_word, mut hyphen } =
            choose(start, limit, next_break);
        let mut too_wide = broken_word;
        // A word that may not be broken keeps its line to itself and overflows the box,
        // as a browser leaves a word with `overflow-wrap: normal`.
        let overflowing = broken_word && !self.breaks_words_at(start);
        if overflowing {
            end = self.word_end(start);
            inked = line_width(&self.glyphs[start..end], false);
            broken_word = false;
            hyphen = false;
            *next_break = self.breaks.partition_point(|opportunity| opportunity.glyph <= end);
        }
        let mut reshaped = self.reshape_at_breaks(start..end);
        while let Some(shape) = &reshaped {
            let width = line_width(&shape.glyphs, hyphen);
            if width <= limit
                || overflowing
                || self.glyphs[start].start == self.glyphs[end - 1].start
            {
                inked = width;
                break;
            }

            // Context removal made this line wider. Retreat to a Unicode break when
            // possible, otherwise shorten it proportionally and keep its clusters intact.
            let ratio = (limit / width).clamp(0.0, 0.98);
            let shorter = start + ((end - start) as f32 * ratio) as usize;
            let before = self.breaks.partition_point(|opportunity| opportunity.glyph <= shorter);
            let previous = before
                .checked_sub(1)
                .and_then(|index| self.breaks.get(index))
                .filter(|opportunity| opportunity.glyph > start && !opportunity.mandatory);
            let old_range = start..end;
            if let Some(opportunity) = previous {
                end = opportunity.glyph;
                hyphen = opportunity.hyphen;
                broken_word = false;
            } else {
                end = (start + 1..=shorter)
                    .rev()
                    .find(|index| self.glyphs[*index - 1].start != self.glyphs[*index].start)
                    .unwrap_or_else(|| {
                        start
                            + self.glyphs[old_range]
                                .iter()
                                .take_while(|glyph| glyph.start == self.glyphs[start].start)
                                .count()
                    });
                hyphen = false;
                broken_word = true;
                too_wide = true;
            }
            *next_break = self.breaks.partition_point(|opportunity| opportunity.glyph <= end);
            inked = line_width(&self.glyphs[start..end], hyphen);
            reshaped = self.reshape_at_breaks(start..end);
        }

        (end, inked, (broken_word, too_wide), hyphen, reshaped)
    }

    /// Breaks the text into lines and positions them, each beside the floats `bands` describe.
    /// A line is as wide as the room the bands leave over its whole height; a line whose first
    /// word does not fit that room moves down to where the bands next change, until it fits or
    /// no float is beside it.
    pub(super) fn break_lines_from(
        &self,
        width: f32,
        align: TextAlign,
        bands: &[Band],
        indent: f32,
        from: Option<(usize, f32)>,
        mut choose: impl FnMut(usize, f32, &mut usize) -> Chosen,
    ) -> Vec<Line> {
        if self.runs.is_empty() {
            return Vec::new();
        }

        let bands = if width.is_finite() && width > 0.0 { bands } else { &[] };
        let mut y = 0.0;
        let mut lines = Vec::new();
        let mut start = 0;
        let mut next_break = 0;
        if let Some((glyph, top)) = from {
            (start, y) = (glyph.min(self.glyphs.len()), top);
            next_break = self.breaks.partition_point(|opportunity| opportunity.glyph <= start);
        }

        // Only a text's first line moves in by its indent.
        let indent = if from.is_some() {
            0.0
        } else {
            indent.clamp(-width.abs().min(100_000.0), width.abs().min(100_000.0))
        };
        while start < self.glyphs.len() {
            let lead = if lines.is_empty() { indent } else { 0.0 };
            let resume = next_break;
            // The insets the line is known to need at least: those of a taller try at `y`.
            let mut least = (0.0_f32, 0.0_f32);
            let (end, inked, broken_word, hyphen, reshaped, (left, right), (height, ascent)) = loop {
                let here = float::insets(bands, y, 0.0);
                let (left, right) = (here.0.max(least.0), here.1.max(least.1));
                let lower =
                    if left > 0.0 || right > 0.0 { float::next_edge(bands, y) } else { None };
                if let Some(lower) = lower
                    && width - left - right <= 0.0
                {
                    (y, least) = (lower, (0.0, 0.0));
                    continue;
                }

                next_break = resume;
                let limit = width - left - right - lead + 0.01;
                let (end, inked, broken_word, hyphen, reshaped) =
                    self.line_at(start, limit, &mut next_break, &mut choose);
                if let Some(lower) = lower
                    && broken_word.1
                {
                    (y, least) = (lower, (0.0, 0.0));
                    continue;
                }
                let metrics = self.metrics(&(start..end));
                let over = float::insets(bands, y, metrics.0);
                if over.0 > left || over.1 > right {
                    least = (left.max(over.0), right.max(over.1));
                    continue;
                }

                break (end, inked, broken_word.0, hyphen, reshaped, (left, right), metrics);
            };

            lines.push(Line {
                glyphs: start..end,
                reshaped: reshaped.map(Rc::new),
                x: left + lead,
                y,
                width: inked,
                height,
                ascent,
                space_stretch: 0.0,
                leader_fill: 0.0,
                broken_word,
                hyphen,
                clamped: false,
                ellipsis: false,
                align,
                inset: left + right,
            });
            y += height;
            start = end;
        }

        let count = lines.len();

        for (index, line) in lines.iter_mut().enumerate() {
            let inset = line.inset + if index == 0 { indent } else { 0.0 };
            let free = (width - inset - line.width).max(0.0);

            if !width.is_finite() {
                continue;
            }

            if self.has_leaders {
                let (_, runs, range) = line.content(self);
                let start = runs.partition_point(|run| run.glyphs.end <= range.start);
                let leaders = runs[start..]
                    .iter()
                    .take_while(|run| run.glyphs.start < range.end)
                    .filter(|run| self.spans[run.span].is_leader())
                    .count();
                if leaders > 0 {
                    line.leader_fill = free / leaders as f32;
                    line.width += free;
                    continue;
                }
            }
            let last = index + 1 == count || self.ends_with_newline(&line.glyphs);
            let explicit = if last { self.spans.first().and_then(|s| s.align_last) } else { None };
            line.align = explicit.unwrap_or(align);
            match line.align {
                TextAlign::Left => {}
                TextAlign::Center => line.x += free * 0.5,
                TextAlign::Right
                    if self
                        .spans
                        .first()
                        .is_some_and(|s| s.paragraph_rtl == Some(true) && s.no_wrap) =>
                {
                    // The inline start of an overflowing RTL line stays at the right edge.
                    line.x += width - inset - line.width;
                }
                TextAlign::Right => line.x += free,
                TextAlign::Justify => {
                    let (glyphs, _, range) = line.content(self);
                    let spaces = inner_spaces(&glyphs[range]);

                    if (!last || explicit.is_some()) && spaces > 0 {
                        // The available inline extent is floored and the
                        // occupied extent rounded out before justification.
                        let free = if self.spans.first().is_some_and(Span::layout_unit_advances) {
                            let unit = 0.75 / 64.;
                            (((width - inset) / unit).floor() - (line.width / unit).ceil()).max(0.)
                                * unit
                        } else {
                            free
                        };
                        line.space_stretch = free / spaces as f32;
                    }
                }
            }
        }

        lines
    }

    /// Keeps the first `max` lines. When lines are left out and `overflow` asks for it, the last
    /// line kept ends with an ellipsis: whole clusters leave its end until its text and the
    /// ellipsis fit in `limit`, the width that line had to fit in.
    pub(super) fn clamp(
        &self,
        mut lines: Vec<Line>,
        max: u16,
        overflow: TextOverflow,
        limit: f32,
    ) -> Vec<Line> {
        if lines.len() <= usize::from(max) {
            return lines;
        }

        lines.truncate(usize::from(max));

        if let Some(last) = lines.last_mut() {
            last.clamped = true;

            if overflow == TextOverflow::Ellipsis {
                self.ellipsize(last, limit);
            }
        }

        lines
    }

    /// Ends the line with an ellipsis set in the span and face of the last run it keeps. As in
    /// CSS, the ellipsis belongs to the paragraph rather than to that run: it takes the
    /// paragraph's direction, so it ends the line at the paragraph's end edge.
    fn ellipsize(&self, line: &mut Line, limit: f32) {
        let start = line.glyphs.start;
        let mut end = line.glyphs.end;
        let level = self.base_level(self.glyphs[start].start as usize);
        let mut ellipsis: Option<(usize, &'static str, Vec<Glyph>)> = None;

        let (kept, inked) = loop {
            // Neither the spaces nor the hyphen that ended the line stay before the ellipsis.
            while end > start
                && (self.glyphs[end - 1].hangs() || self.glyphs[end - 1].discretionary)
            {
                end -= 1;
            }

            // The run of the last glyph kept, or of the line's first when none is.
            let last = end.max(start + 1) - 1;
            let run = self.runs.partition_point(|run| run.glyphs.end <= last);
            let run = run.min(self.runs.len() - 1);
            if ellipsis.as_ref().is_none_or(|(shaped_for, _, _)| *shaped_for != run) {
                let (text, glyphs) = self.ellipsis(&self.runs[run], level);
                ellipsis = Some((run, text, glyphs));
            }
            let mark: f32 = ellipsis
                .as_ref()
                .map_or(0.0, |(_, _, glyphs)| glyphs.iter().map(|glyph| glyph.advance).sum());
            let kept = (end > start).then(|| self.reshape_at_breaks(start..end)).flatten();
            let inked = match &kept {
                Some(shape) => line_width(&shape.glyphs, false),
                None => line_width(&self.glyphs[start..end], false),
            };

            if end == start || inked + mark <= limit + 0.01 {
                break (kept, inked + mark);
            }

            let cluster = self.glyphs[end - 1].start;
            while end > start && self.glyphs[end - 1].start == cluster {
                end -= 1;
            }
        };

        let (run, text, glyphs) =
            ellipsis.expect("the ellipsis is shaped before the cut is chosen");
        let mut shape = kept.unwrap_or_else(|| LineShape {
            glyphs: self.glyphs[start..end].to_vec(),
            runs: self
                .runs
                .iter()
                .filter(|run| run.glyphs.start < end && run.glyphs.end > start)
                .map(|run| Run {
                    glyphs: run.glyphs.start.max(start) - start..run.glyphs.end.min(end) - start,
                    ..run.clone()
                })
                .collect(),
            styled: None,
            ellipsis: None,
        });
        let first = shape.glyphs.len();

        shape.glyphs.extend(glyphs);
        shape.runs.push(Run { glyphs: first..shape.glyphs.len(), level, ..self.runs[run].clone() });
        shape.ellipsis = Some(text);

        // The free room grows by what the line lost, and the alignment shares it out again.
        let share = match line.align {
            TextAlign::Center => 0.5,
            TextAlign::Right => 1.0,
            TextAlign::Left | TextAlign::Justify => 0.0,
        };
        if share > 0.0 && limit.is_finite() {
            line.x += share * ((limit - inked).max(0.0) - (limit - line.width).max(0.0));
        }

        line.glyphs = start..end;
        line.reshaped = Some(Rc::new(shape));
        line.width = inked;
        line.space_stretch = 0.0;
        line.leader_fill = 0.0;
        line.hyphen = false;
        line.ellipsis = true;
    }

    /// The ellipsis shaped in the span and face of `run` at the paragraph's `level`: U+2026, or
    /// three periods when the face has no glyph for it.
    fn ellipsis(&self, run: &Run, level: Level) -> (&'static str, Vec<Glyph>) {
        let text = if fonts().face(run.face).covers('\u{2026}') { "\u{2026}" } else { "..." };
        let mut glyphs = Vec::new();

        shape_segment(text, 0, run.face, &self.spans[run.span], level, None, &mut glyphs);

        (text, glyphs)
    }

    /// The base embedding level of the paragraph holding the byte `offset` of the text:
    /// left to right when the text needs no bidi analysis.
    fn base_level(&self, offset: usize) -> Level {
        let index = self.paragraphs.partition_point(|paragraph| paragraph.range.end <= offset);

        self.paragraphs.get(index).map_or_else(Level::ltr, |paragraph| paragraph.level)
    }

    fn unsafe_boundary(&self, index: usize) -> bool {
        if index == 0 || index == self.glyphs.len() {
            return false;
        }
        let glyph = &self.glyphs[index];
        if glyph.unsafe_to_break {
            return true;
        }
        if self.paragraphs.is_empty() {
            return false;
        }
        // Style and font boundaries are shaped in separate buffers with joining context.
        // Their first glyph may have no interior-cluster safety flag.
        let run = self.runs.partition_point(|run| run.glyphs.end <= index);
        self.runs[run].glyphs.start == index
            && self.runs[run].level.is_rtl()
            && self.runs[run - 1].level.is_rtl()
            && !glyph.whitespace
            && !self.glyphs[index - 1].whitespace
    }

    fn reshape_at_breaks(&self, range: Range<usize>) -> Option<LineShape> {
        if !(self.unsafe_boundary(range.start) || self.unsafe_boundary(range.end)) {
            return None;
        }
        let left = self.glyphs[range.start].start as usize;
        let right = self.glyphs[range.end - 1].end as usize;
        let first = self.runs.partition_point(|run| run.glyphs.end <= range.start);
        let mut shape =
            LineShape { glyphs: Vec::new(), runs: Vec::new(), styled: None, ellipsis: None };
        for run in &self.runs[first..] {
            let start = range.start.max(run.glyphs.start);
            let end = range.end.min(run.glyphs.end);
            if start >= end {
                break;
            }
            let first_glyph = shape.glyphs.len();
            let original = &self.glyphs[start..end];
            let from = original[0].start as usize;
            let to = original[original.len() - 1].end as usize;
            if original[0].discretionary {
                shape.glyphs.extend_from_slice(original);
            } else {
                shape_segment(
                    &self.text[from..to],
                    from,
                    run.face,
                    &self.spans[run.span],
                    run.level,
                    run.level.is_rtl().then(|| (&self.text[left..from], &self.text[to..right])),
                    &mut shape.glyphs,
                );
            }
            shape.runs.push(Run { glyphs: first_glyph..shape.glyphs.len(), ..run.clone() });
        }
        Some(shape)
    }

    pub(super) fn reorder_runs(
        &self,
        glyphs: &[Glyph],
        runs: &[Run],
        range: &Range<usize>,
    ) -> Option<Vec<usize>> {
        if self.paragraphs.is_empty() || range.is_empty() {
            return None;
        }
        let offset = glyphs[range.start].start as usize;
        let paragraph =
            self.paragraphs.get(self.paragraphs.partition_point(|p| p.range.end <= offset))?;
        let start = runs.partition_point(|run| run.glyphs.end <= range.start);
        let end = runs.partition_point(|run| run.glyphs.start < range.end);
        let whitespace =
            glyphs[range.clone()].iter().rev().take_while(|glyph| glyph.hangs()).count();
        let trailing_start = range.end - whitespace;
        let levels = runs[start..end]
            .iter()
            .map(|run| {
                if run.glyphs.start.max(range.start) >= trailing_start {
                    paragraph.level
                } else {
                    run.level
                }
            })
            .collect::<Vec<_>>();
        Some(BidiInfo::reorder_visual(&levels).into_iter().map(|run| start + run).collect())
    }

    /// The widest piece between two break opportunities, as CSS's min-content width: the
    /// narrowest the text can be set without breaking inside a word.
    pub(super) fn min_content_width(&self) -> f32 {
        let mut widest = 0.0_f32;
        let mut start = 0;

        for opportunity in &self.breaks {
            if opportunity.glyph > start && opportunity.glyph <= self.glyphs.len() {
                let piece = &self.glyphs[start..opportunity.glyph];
                widest = widest.max(line_width(piece, opportunity.hyphen));
                start = opportunity.glyph;
            }
        }
        if start < self.glyphs.len() {
            widest = widest.max(line_width(&self.glyphs[start..], false));
        }

        widest
    }

    /// Whether `other` breaks into lines of the same extent as this text at every width, so a
    /// box sized for one fits the other exactly. The glyphs may differ, but not their advances,
    /// clusters, spacing, break opportunities or line metrics; and neither text may have a line
    /// that is shaped again at a break, since that shaping depends on the characters.
    pub(super) fn breaks_like(&self, other: &Shaped) -> bool {
        let settled = |shaped: &Shaped| {
            shaped.paragraphs.is_empty() && shaped.glyphs.iter().all(|glyph| !glyph.unsafe_to_break)
        };
        let newline =
            |shaped: &Shaped, glyph: &Glyph| shaped.text.as_bytes()[glyph.start as usize] == b'\n';
        let glyphs = self.glyphs.len() == other.glyphs.len()
            && self.glyphs.iter().zip(&other.glyphs).enumerate().all(|(index, (left, right))| {
                let cluster_starts =
                    |glyphs: &[Glyph]| index == 0 || glyphs[index - 1].start != glyphs[index].start;

                left.advance.to_bits() == right.advance.to_bits()
                    && left.whitespace == right.whitespace
                    && left.discretionary == right.discretionary
                    && left.control == right.control
                    && newline(self, left) == newline(other, right)
                    && cluster_starts(&self.glyphs) == cluster_starts(&other.glyphs)
            });
        let breaks = self.breaks.len() == other.breaks.len()
            && self.breaks.iter().zip(&other.breaks).all(|(left, right)| {
                (left.glyph, left.mandatory, left.hyphen)
                    == (right.glyph, right.mandatory, right.hyphen)
            });
        let runs = self.runs.len() == other.runs.len()
            && self.runs.iter().zip(&other.runs).all(|(left, right)| {
                (left.span, left.face, &left.glyphs, left.level)
                    == (right.span, right.face, &right.glyphs, right.level)
            });
        let metrics = self.spans.len() == other.spans.len()
            && self.spans.iter().zip(&other.spans).all(|(left, right)| {
                left.size.to_bits() == right.size.to_bits() && left.line_height == right.line_height
            });

        settled(self) && settled(other) && glyphs && breaks && runs && metrics
    }

    fn ends_with_newline(&self, glyphs: &Range<usize>) -> bool {
        glyphs.end > glyphs.start
            && self.text.as_bytes()[self.glyphs[glyphs.end - 1].start as usize] == b'\n'
    }
}

/// The width of a line holding these glyphs: without the whitespace that ends it, and with the
/// soft hyphen it ends at when `hyphen` is set.
pub(super) fn line_width(glyphs: &[Glyph], hyphen: bool) -> f32 {
    let end = if hyphen {
        glyphs.len()
    } else {
        glyphs
            .iter()
            .rposition(|glyph| !glyph.hangs() && !glyph.discretionary)
            .map_or(0, |last| last + 1)
    };
    glyphs[..end]
        .iter()
        .enumerate()
        .filter(|(index, glyph)| !glyph.discretionary || hyphen && index + 1 == end)
        .fold(0., |pen, (_, glyph)| pen + glyph.advance_at(pen))
}

/// Spaces followed by ink are the only ones justification stretches.
fn inner_spaces(glyphs: &[Glyph]) -> usize {
    let Some(last_inked) = glyphs.iter().rposition(|glyph| !glyph.hangs() && !glyph.discretionary)
    else {
        return 0;
    };
    glyphs[..last_inked].iter().filter(|glyph| glyph.whitespace).count()
}

fn needs_bidi(character: char) -> bool {
    !character.is_ascii()
        && matches!(
            bidi_class(character),
            BidiClass::R
                | BidiClass::AL
                | BidiClass::AN
                | BidiClass::RLE
                | BidiClass::RLO
                | BidiClass::RLI
                | BidiClass::LRE
                | BidiClass::LRO
                | BidiClass::LRI
                | BidiClass::FSI
        )
}

pub(super) fn invisible_control(character: char) -> bool {
    character.is_control()
        || matches!(character, '\u{200e}' | '\u{200f}' | '\u{061c}'
        | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

fn shape_segment(
    text: &str,
    base: usize,
    face_id: FaceId,
    span: &Span,
    level: Level,
    context: Option<(&str, &str)>,
    glyphs: &mut Vec<Glyph>,
) {
    let face = fonts().face(face_id);
    // HTML uses NBSP to protect a collapsible space next to an atomic
    // inline from trimming. Shape both edges as spaces for pair kerning.
    // Keep the original bytes and no-break flags for line breaking.
    let leading = span.pixel_metrics && text.starts_with('\u{a0}');
    let trailing = span.pixel_metrics && text.ends_with('\u{a0}');
    let mut spaced;
    let run = if leading || trailing {
        spaced = text.to_owned();
        if trailing {
            spaced.pop();
            spaced.push(' ');
        }
        if leading && spaced.starts_with('\u{a0}') {
            spaced.replace_range(..'\u{a0}'.len_utf8(), " ");
        }
        &spaced
    } else {
        text
    };
    let shaped = fonts().shape_run(
        face_id,
        run,
        level.is_rtl(),
        context,
        span.features.as_deref().unwrap_or_default(),
    );
    // Blink uses layout units for glyph advances, but keeps letter spacing
    // in CSS pixels. The emitted font size may have a different precision.
    let advance_size = if span.layout_unit_advances() {
        (span.size * 64. / 0.75).floor() * 0.75 / 64.
    } else {
        span.size
    };
    // Linux print hints the bundled Arabic fallback on whole CSS pixels.
    // Retain the shaped offsets, including marks with zero advance.
    let hinted = span.pixel_metrics && face_id == crate::fonts::ARABIC_FACE;
    let scale = span.size / face.units_per_em;
    let infos = shaped.glyph_infos();
    let positions = shaped.glyph_positions();
    let first = glyphs.len();

    for (info, position) in infos.iter().zip(positions) {
        // Leading U+00A0 occupied two bytes before shaping. Restore the
        // byte offset of every subsequent cluster, including in RTL runs.
        let start = info.cluster as usize + usize::from(leading && info.cluster != 0);
        let character = text[start..].chars().next().unwrap_or(' ');
        let control = invisible_control(character);

        glyphs.push(Glyph {
            id: info.glyph_id as u16,
            advance: if character == '\t' {
                use crate::layout::style::TabSize;
                match span.tab_size {
                    TabSize::Spaces(n) => {
                        n * (face.character_width(' ', span.size)
                            + span.letter_spacing
                            + span.word_spacing)
                            .max(0.)
                    }
                    TabSize::Points(pt) => pt,
                }
            } else if control {
                0.0
            } else {
                let separator = matches!(character, ' ' | '\u{a0}' | '\u{1361}');
                let advance = position.x_advance as f32 * (advance_size / face.units_per_em);
                let width = if hinted { (advance / 0.75).round() * 0.75 } else { advance };
                width + span.letter_spacing + if separator { span.word_spacing } else { 0.0 }
            },
            // A control has no ink offset. Use its spare offset for the
            // minimum tab advance (CSS Text 3) without growing every glyph.
            x_offset: if character == '\t' {
                face.character_width('0', span.size) * 0.5
            } else {
                position.x_offset as f32 * scale
            },
            y_offset: position.y_offset as f32 * scale,
            start: (base + start) as u32,
            end: 0,
            whitespace: character.is_whitespace(),
            no_break: matches!(character, '\u{a0}' | '\u{2007}' | '\u{202f}'),
            discretionary: false,
            automatic_hyphen: false,
            control,
            unsafe_to_break: info.unsafe_to_break(),
        });
    }

    // Line breaking uses logical order. Keep the shaper's order within each cluster.
    if level.is_rtl() {
        glyphs[first..].sort_by_key(|glyph| glyph.start);
    }
    let mut end = (base + text.len()) as u32;
    for cluster in glyphs[first..].chunk_by_mut(|a, b| a.start == b.start).rev() {
        let unsafe_to_break = cluster.iter().any(|glyph| glyph.unsafe_to_break);
        for glyph in cluster.iter_mut() {
            glyph.end = end;
            glyph.unsafe_to_break = unsafe_to_break;
        }
        end = cluster[0].start;
    }
}

/// A face's ascent, descent (positive) and line gap at `size`, in points, each rounded to whole
/// CSS pixels as Chromium rounds them, so that lines are as far apart as in a browser. Chromium
/// rounds the font file's own metrics, not the standard-14 substitutes in `ascent` and
/// `descent`.
pub(super) fn pixel_metrics(face: &crate::fonts::Face, size: f32) -> (f32, f32, f32) {
    const PIXELS: f32 = 4.0 / 3.0;
    let round = |value: f32| (value * size * PIXELS).round() / PIXELS;
    let (ascent, descent, gap) = face.file_metrics;
    (round(ascent), round(-descent), round(gap))
}

/// Chromium keeps lengths in 64ths of a CSS pixel, rounded down. Over the lines of a page the
/// difference decides which pixel a baseline near the middle of two is drawn on.
const LAYOUT_UNITS: f32 = 64.0;

/// Rounds points down to a `parts`-th of a CSS pixel, with a little allowance for float arithmetic.
fn floor_to_fraction(points: f32, parts: f32) -> f32 {
    const PIXEL: f32 = 0.75;
    (points / PIXEL * parts + 0.001 * parts.sqrt()).floor() / parts * PIXEL
}

/// Maps the Unicode break opportunities of the text onto glyph positions.
/// The bytes of a span whose `white-space` or `word-break` moves its break opportunities.
struct BreakRule {
    bytes: Range<usize>,
    no_wrap: bool,
    word_break: crate::layout::style::WordBreak,
}

fn find_breaks(
    text: &str,
    glyphs: &[Glyph],
    rules: &[BreakRule],
    pixel_metrics: bool,
) -> Vec<Opportunity> {
    use crate::layout::style::WordBreak;

    let mut breaks = Vec::new();
    let mut glyph = 0usize;
    let rule_at = |offset: usize| rules.iter().find(|rule| rule.bytes.contains(&offset));

    // Chromium also breaks after a hyphen between a letter or digit and a digit, as in
    // "E-302" or "12-34", where Unicode's rules keep the hyphen with the number. Only HTML
    // documents follow it; a native document keeps the number whole.
    let hyphens = text.match_indices('-').filter(|_| pixel_metrics).filter_map(|(at, _)| {
        let before = text[..at].chars().next_back()?;
        let after = text[at + 1..].chars().next()?;
        (before.is_alphanumeric() && after.is_ascii_digit())
            .then_some((at + 1, BreakOpportunity::Allowed))
    });
    let mut opportunities: Vec<(usize, BreakOpportunity)> = linebreaks(text).collect();
    let unicode = opportunities.len();
    opportunities.extend(hyphens);
    // `word-break: break-all` breaks between any two clusters of letters.
    if rules.iter().any(|rule| rule.word_break == WordBreak::BreakAll) {
        let letters = glyphs.windows(2).filter_map(|pair| {
            let offset = pair[1].start as usize;
            let before = text[..offset].chars().next_back()?;
            let after = text[offset..].chars().next()?;
            (pair[0].start != pair[1].start
                && !before.is_whitespace()
                && !after.is_whitespace()
                && rule_at(offset).is_some_and(|rule| rule.word_break == WordBreak::BreakAll))
            .then_some((offset, BreakOpportunity::Allowed))
        });
        opportunities.extend(letters);
    }
    if opportunities.len() > unicode {
        opportunities.sort_by_key(|(offset, _)| *offset);
        opportunities.dedup_by_key(|(offset, _)| *offset);
    }

    for (offset, opportunity) in opportunities {
        if offset >= text.len() && opportunity != BreakOpportunity::Mandatory {
            continue;
        }

        while glyph < glyphs.len() && (glyphs[glyph].start as usize) < offset {
            glyph += 1;
        }

        let mandatory = opportunity == BreakOpportunity::Mandatory && offset < text.len();

        // A space in `nowrap` text, which comes before the break, is no place to break.
        if !mandatory && offset > 0 && rule_at(offset - 1).is_some_and(|rule| rule.no_wrap) {
            continue;
        }

        // `word-break: keep-all` breaks only between words, CJK text included.
        if !mandatory
            && offset > 0
            && rule_at(offset - 1).is_some_and(|rule| rule.word_break == WordBreak::KeepAll)
            && text[..offset].chars().next_back().is_some_and(char::is_alphanumeric)
            && text[offset..].chars().next().is_some_and(char::is_alphanumeric)
        {
            continue;
        }

        // Browsers keep a slash with the letter after it, so a path or URL is one word.
        if !mandatory
            && text[..offset].ends_with('/')
            && text[offset..].chars().next().is_some_and(char::is_alphanumeric)
        {
            continue;
        }

        if glyph > 0 && (glyph < glyphs.len() || mandatory) {
            let hyphen = text[..offset].ends_with('\u{00ad}');
            breaks.push(Opportunity { glyph, mandatory, hyphen });
        }
    }

    breaks
}

/// The advance of a string set in one face, for the flow drawing.
pub fn measure(text: &str, face_id: FaceId, size: f32) -> f32 {
    let face = fonts().face(face_id);
    let shaped = fonts().shape(face_id, text);
    let units: i32 = shaped.glyph_positions().iter().map(|position| position.x_advance).sum();

    units as f32 * size / face.units_per_em
}

impl Span {
    fn line_metrics(&self, face: &crate::fonts::Face) -> (f32, f32, f32) {
        // As in CSS, the leading (the line height less the glyphs' ascent and descent) is
        // shared equally above and below the glyphs. The font's own metrics keep their exact
        // arithmetic, so documents without `lineMetrics` lay out to the same bytes. Pixel
        // metrics put a whole number of CSS pixels above the glyphs, rounded down, as Chromium
        // does.
        if self.pixel_metrics {
            let (face_ascent, face_descent, gap) = pixel_metrics(face, self.size);
            let line_height = self.line_height.map_or(face_ascent + face_descent + gap, |set| {
                floor_to_fraction(set, LAYOUT_UNITS)
            });
            let leading = line_height - (face_ascent + face_descent);
            (line_height, floor_to_fraction(leading / 2.0, 1.0), face_ascent)
        } else {
            let natural = (face.line_gap + face.ascent - face.descent) * self.size;
            let line_height = self.line_height.unwrap_or(natural);
            let leading = line_height - (face.ascent - face.descent) * self.size;
            (line_height, leading / 2.0, face.ascent * self.size)
        }
    }
    pub(super) fn baseline_offset(&self, face: &crate::fonts::Face, line: &Line) -> f32 {
        use super::style::VerticalAlign;
        if self.vertical_align == VerticalAlign::Baseline {
            return self.baseline_shift;
        }
        let (height, leading, ascent) = self.line_metrics(face);
        let top =
            if self.vertical_align == VerticalAlign::Bottom { line.height - height } else { 0. };
        line.ascent - top - leading - ascent + self.baseline_shift
    }
}

#[cfg(test)]
pub(super) mod tests {
    use std::rc::Rc;

    use super::{Decoration, Shaped, Span};
    use crate::fonts::{ARCHIVO_REGULAR, Feature};
    use crate::layout::float::Band;
    use crate::layout::hyphenate::{Exceptions, Hyphenation};
    use crate::layout::style::{Color, Hyphens, TextAlign, TextOverflow, TextWrap};

    pub(in crate::layout) fn shaped(text: &str) -> Shaped {
        Shaped::new(vec![span(text)])
    }

    fn span(text: &str) -> Span {
        Span {
            text: text.to_owned(),
            generated: None,
            face: ARCHIVO_REGULAR,
            slanted: false,
            requested_weight: 400.0,
            decoration: Decoration::default(),
            size: 10.0,
            color: Color::BLACK,
            opacity: None,
            hidden: false,
            break_words: true,
            no_wrap: false,
            word_spacing: 0.0,
            baseline_shift: 0.0,
            vertical_align: Default::default(),
            align_last: None,
            word_break: crate::layout::style::WordBreak::Normal,
            tab_size: Default::default(),
            paragraph_rtl: None,
            letter_spacing: 0.0,
            line_height: None,
            background: None,
            href: None,
            lang: None,
            hyphens: Hyphens::Manual,
            hyphenation: None,
            features: None,
            pixel_metrics: false,
            print_hyphens: false,
        }
    }

    /// The glyph indexes where a line may break in `text`, set with whole-pixel line metrics
    /// (as HTML documents are) or without (as native documents are).
    fn break_glyphs(text: &str, pixel_metrics: bool) -> Vec<usize> {
        let shaped = Shaped::new(vec![Span { pixel_metrics, ..span(text) }]);
        shaped.breaks.iter().map(|opportunity| opportunity.glyph).collect()
    }

    #[test]
    fn a_line_breaks_after_a_hyphen_before_a_digit() {
        assert_eq!(break_glyphs("E-302 x", true), vec![2, 6]);
        assert_eq!(break_glyphs("12-34 x", true), vec![3, 6]);
        // Unicode's own opportunity after a hyphen between letters stays.
        assert_eq!(break_glyphs("well-known x", true), vec![5, 11]);
        // A hyphen at the start or after a space is a sign, and gains none.
        assert_eq!(break_glyphs("-5 x", true), vec![3]);
        assert_eq!(break_glyphs("a -5 x", true), vec![2, 5]);
    }

    #[test]
    fn a_native_document_keeps_a_hyphen_before_a_digit_with_its_number() {
        assert_eq!(break_glyphs("E-302 x", false), vec![6]);
        assert_eq!(break_glyphs("12-34 x", false), vec![6]);
        assert_eq!(break_glyphs("well-known x", false), vec![5, 11]);
    }

    fn shaped_hyphens(text: &str, lang: &str, hyphens: Hyphens) -> Shaped {
        let hyphenation =
            Hyphenation { lang: Rc::from(lang), exceptions: Rc::new(Exceptions::default()) };

        Shaped::new(vec![Span { hyphens, hyphenation: Some(Rc::new(hyphenation)), ..span(text) }])
    }

    fn shaped_auto(text: &str, lang: &str) -> Shaped {
        shaped_hyphens(text, lang, Hyphens::Auto)
    }

    fn texts(shaped: &Shaped, width: f32) -> Vec<String> {
        shaped
            .lines(width, TextAlign::Left)
            .iter()
            .map(|line| {
                let start = shaped.glyphs[line.glyphs.start].start as usize;
                let end = shaped.glyphs[line.glyphs.end - 1].end as usize;

                shaped.text[start..end].trim_end().to_owned()
            })
            .collect()
    }

    pub(in crate::layout) const COUNTING: &str = "one two three four five six seven eight nine ten eleven twelve \
        thirteen fourteen fifteen sixteen seventeen eighteen";

    /// A float `width` wide and `height` tall at the top of a text box, on its left or right.
    pub(in crate::layout) fn float_band(left: bool, width: f32, height: f32) -> Band {
        let (left, right) = if left { (width, 0.0) } else { (0.0, width) };
        Band { top: 0.0, bottom: height, left, right }
    }

    #[test]
    fn lines_beside_a_band_are_shorter_and_start_after_it() {
        let sample = shaped(COUNTING);
        for left in [true, false] {
            let lines =
                sample.lines_around(105.0, TextAlign::Left, &[float_band(left, 45.0, 26.0)]);
            let beside: Vec<_> = lines.iter().filter(|line| line.y < 26.0).collect();
            assert!(beside.len() > 1, "{lines:?}");
            for line in beside {
                assert!(line.width <= 60.01, "{line:?}");
                assert_eq!(line.x, if left { 45.0 } else { 0.0 }, "{line:?}");
                assert_eq!(line.inset, 45.0);
            }
        }
    }

    #[test]
    fn lines_below_the_last_band_take_the_full_width() {
        let sample = shaped(COUNTING);
        let bands = [
            Band { top: 0.0, bottom: 12.0, left: 45.0, right: 0.0 },
            Band { top: 12.0, bottom: 26.0, left: 0.0, right: 30.0 },
        ];
        let lines = sample.lines_around(105.0, TextAlign::Left, &bands);
        let below: Vec<_> = lines.iter().filter(|line| line.y >= 26.0).collect();
        assert!(!below.is_empty(), "{lines:?}");
        assert!(below.iter().all(|line| line.x == 0.0 && line.inset == 0.0), "{below:?}");
        assert!(below.iter().any(|line| line.width > 75.01), "{below:?}");
    }

    #[test]
    fn a_line_straddling_two_bands_takes_the_narrower() {
        let sample = shaped(COUNTING);
        // The first line, about 12 points tall, starts beside the first band and reaches into
        // the second, which leaves less room on both sides.
        let bands = [
            Band { top: 0.0, bottom: 4.0, left: 10.0, right: 0.0 },
            Band { top: 4.0, bottom: 40.0, left: 40.0, right: 20.0 },
        ];
        let lines = sample.lines_around(105.0, TextAlign::Left, &bands);
        assert_eq!(lines[0].y, 0.0);
        assert!(lines[0].height > 4.0);
        assert_eq!((lines[0].x, lines[0].inset), (40.0, 60.0), "{:?}", lines[0]);
        assert!(lines[0].width <= 45.01, "{:?}", lines[0]);
    }

    #[test]
    fn a_word_wider_than_the_room_beside_a_float_moves_below_it() {
        let word =
            shaped("Pneumonoultramicroscopic").lines(f32::INFINITY, TextAlign::Left)[0].width;
        let sample = shaped("a Pneumonoultramicroscopic word");
        let width = word + 20.0;
        // Beside the float there is room for "a", not for the long word.
        let lines = sample.lines_around(width, TextAlign::Left, &[float_band(true, 40.0, 30.0)]);
        assert!(lines.iter().all(|line| !line.broken_word), "{lines:?}");
        let long = lines
            .iter()
            .find(|line| {
                sample.text[sample.glyphs[line.glyphs.start].start as usize..].starts_with("Pneu")
            })
            .expect("the long word starts a line");
        assert_eq!((long.y, long.x, long.inset), (30.0, 0.0, 0.0), "{lines:?}");
        assert_eq!(lines[0].x, 40.0);

        // A float leaving no room at all: the first line starts below it.
        let lines = sample.lines_around(width, TextAlign::Left, &[float_band(false, width, 30.0)]);
        assert_eq!(lines[0].y, 30.0);
    }

    #[test]
    fn justified_and_centred_lines_use_the_shortened_width() {
        let sample = shaped(COUNTING);
        let band = [float_band(true, 45.0, 26.0)];

        let centred = sample.lines_around(105.0, TextAlign::Center, &band);
        for line in centred.iter().filter(|line| line.y < 26.0) {
            assert!((line.x - (45.0 + (60.0 - line.width) / 2.0)).abs() < 0.01, "{line:?}");
        }
        let justified = sample.lines_around(105.0, TextAlign::Justify, &band);
        let beside: Vec<_> = justified.iter().filter(|line| line.y < 26.0).collect();
        assert!(beside.len() > 1);
        for line in beside {
            let (glyphs, _, range) = line.content(&sample);
            let spaces = super::inner_spaces(&glyphs[range]) as f32;
            assert!((line.width + spaces * line.space_stretch - 60.0).abs() < 0.01, "{line:?}");
            assert_eq!(line.x, 45.0);
        }
    }

    /// The lines `floatExclusion` gave before bands, as bits: (glyphs, x, y, width,
    /// space stretch), for a 45 x 26 float on the left and then the right of a 105-point box,
    /// aligned left, justified and centred.
    pub(in crate::layout) const FLOAT_EXCLUSION_LINES: [&str; 6] = [
        "[(0..14, 1110704128, 0, 1114536674, 0), (14..27, 1110704128, 1093538940, 1111852318, 0), (27..39, 1110704128, 1101927548, 1112187864, 0), (39..62, 0, 1107464029, 1120010240, 0), (62..87, 0, 1110316156, 1120702300, 0), (87..105, 0, 1113168283, 1117830513, 0), (105..113, 0, 1115852637, 1108994949, 0)]",
        "[(0..14, 1110704128, 0, 1114536674, 1044549376), (14..27, 1110704128, 1093538940, 1111852318, 1084877704), (27..39, 1110704128, 1101927548, 1112187864, 1091924128), (39..62, 0, 1107464029, 1120010240, 1076538027), (62..87, 0, 1110316156, 1120702300, 1068373120), (87..105, 0, 1113168283, 1117830513, 1103432252), (105..113, 0, 1115852637, 1108994949, 0)]",
        "[(0..14, 1110753935, 0, 1114536674, 0), (14..27, 1112096113, 1093538940, 1111852318, 0), (27..39, 1111928340, 1101927548, 1112187864, 0), (39..62, 1082130432, 1107464029, 1120010240, 0), (62..87, 1068373120, 1110316156, 1120702300, 0), (87..105, 1095043644, 1113168283, 1117830513, 0), (105..113, 1107626558, 1115852637, 1108994949, 0)]",
        "[(0..14, 0, 0, 1114536674, 0), (14..27, 0, 1093538940, 1111852318, 0), (27..39, 0, 1101927548, 1112187864, 0), (39..62, 0, 1107464029, 1120010240, 0), (62..87, 0, 1110316156, 1120702300, 0), (87..105, 0, 1113168283, 1117830513, 0), (105..113, 0, 1115852637, 1108994949, 0)]",
        "[(0..14, 0, 0, 1114536674, 1044549376), (14..27, 0, 1093538940, 1111852318, 1084877704), (27..39, 0, 1101927548, 1112187864, 1091924128), (39..62, 0, 1107464029, 1120010240, 1076538027), (62..87, 0, 1110316156, 1120702300, 1068373120), (87..105, 0, 1113168283, 1117830513, 1103432252), (105..113, 0, 1115852637, 1108994949, 0)]",
        "[(0..14, 1044549376, 0, 1114536674, 0), (14..27, 1084877704, 1093538940, 1111852318, 0), (27..39, 1083535520, 1101927548, 1112187864, 0), (39..62, 1082130432, 1107464029, 1120010240, 0), (62..87, 1068373120, 1110316156, 1120702300, 0), (87..105, 1095043644, 1113168283, 1117830513, 0), (105..113, 1107626558, 1115852637, 1108994949, 0)]",
    ];

    /// Each line's glyphs, x, y, width and space stretch, as bits.
    pub(in crate::layout) fn line_bits(lines: &[super::Line]) -> String {
        let bits: Vec<_> = lines
            .iter()
            .map(|line| {
                let (x, y, width) = (line.x.to_bits(), line.y.to_bits(), line.width.to_bits());
                (line.glyphs.clone(), x, y, width, line.space_stretch.to_bits())
            })
            .collect();
        format!("{bits:?}")
    }

    #[test]
    fn one_band_equals_the_old_float_exclusion() {
        let sample = shaped(COUNTING);
        let mut expected = FLOAT_EXCLUSION_LINES.iter();
        for left in [true, false] {
            for align in [TextAlign::Left, TextAlign::Justify, TextAlign::Center] {
                let lines = sample.lines_around(105.0, align, &[float_band(left, 45.0, 26.0)]);
                assert_eq!(line_bits(&lines), *expected.next().expect("lines"), "{left} {align:?}");
            }
        }
    }

    #[test]
    fn optimal_line_breaking_reads_the_bands() {
        let sample = shaped(COUNTING);
        // The first line has the full width; the plan made for it must not hold for the lines
        // beside the floats below.
        let top = sample.lines(105.0, TextAlign::Left)[0].height;
        let bands = [
            Band { top, bottom: 36.0, left: 45.0, right: 0.0 },
            Band { top: 36.0, bottom: 50.0, left: 0.0, right: 25.0 },
        ];
        for align in [TextAlign::Left, TextAlign::Justify] {
            let lines = sample.lines_wrapped(105.0, align, TextWrap::Pretty, &bands, 0.0);
            assert!(lines.len() > 3, "{lines:?}");
            for line in &lines {
                let (left, right) = crate::layout::float::insets(&bands, line.y, line.height);
                assert_eq!(line.inset, left + right, "{line:?}");
                assert!(line.width <= 105.0 - left - right + 0.01, "{line:?}");
                assert!(line.x >= left - 0.01, "{line:?}");
            }
            assert_eq!(lines[0].inset, 0.0);
            assert!(lines.iter().any(|line| line.y >= 50.0 && line.inset == 0.0));
        }
    }

    #[test]
    fn explicit_rtl_places_terminal_punctuation_outside_the_latin_run() {
        let mut latin = span("Hello.");
        latin.paragraph_rtl = Some(true);
        let shaped = Shaped::new(vec![latin]);
        assert!(!shaped.runs.first().unwrap().level.is_rtl());
        assert!(shaped.runs.last().unwrap().level.is_rtl());
        assert_eq!(shaped.text, "Hello.");
    }

    #[test]
    fn mixed_direction_runs_keep_numeric_order_and_arabic_joining() {
        let mixed = shaped("Invoice (42) مرحبا");
        let line = &mixed.lines(f32::INFINITY, TextAlign::Left)[0];
        assert!(mixed.reorder_runs(&mixed.glyphs, &mixed.runs, &line.glyphs).is_some());
        assert!(mixed.runs.iter().any(|run| run.level.is_rtl()));
        let digits = mixed
            .glyphs
            .iter()
            .filter_map(|g| {
                let text = &mixed.text[g.start as usize..g.end as usize];
                text.as_bytes().first().filter(|b| b.is_ascii_digit()).copied()
            })
            .collect::<Vec<_>>();
        assert_eq!(&digits, b"42");
        let joined = shaped("مرحبا");
        let mut first = joined.spans[0].clone();
        first.text = "مر".into();
        let mut second = joined.spans[0].clone();
        second.text = "حبا".into();
        let split = Shaped::new(vec![first, second]);
        assert_eq!(
            joined.glyphs.iter().map(|g| g.id).collect::<Vec<_>>(),
            split.glyphs.iter().map(|g| g.id).collect::<Vec<_>>()
        );
    }

    #[test]
    fn rejoins_arabic_at_each_line_edge_without_losing_source_clusters() {
        let word = "بببببببببببب";
        let original = shaped(word);
        let lines = original.lines(30.0, TextAlign::Left);
        assert!(lines.len() > 1);
        assert!(lines.iter().all(|line| line.width <= 30.01));
        assert!(lines.iter().all(|line| line.reshaped.is_some()));
        let mut rebuilt = String::new();
        for line in &lines {
            let original_glyphs = &original.glyphs[line.glyphs.clone()];
            let from = original_glyphs[0].start as usize;
            let to = original_glyphs[original_glyphs.len() - 1].end as usize;
            assert_eq!(from, rebuilt.len());
            let source = &word[from..to];
            rebuilt.push_str(source);
            let isolated = shaped(source);
            let (glyphs, _, range) = line.content(&original);
            let drawn: Vec<_> = glyphs[range].iter().map(|glyph| glyph.id).collect();
            let expected: Vec<_> = isolated.glyphs.iter().map(|glyph| glyph.id).collect();
            assert_eq!(drawn, expected, "line edges must use their unjoined glyphs");
        }
        assert_eq!(rebuilt, word);
    }

    #[test]
    fn a_discretionary_hyphen_only_adds_width_when_chosen() {
        let word = shaped("re\u{00ad}make");
        let compact = word.lines(f32::INFINITY, TextAlign::Left);
        assert!(!compact[0].hyphen);
        let plain = shaped("remake").lines(f32::INFINITY, TextAlign::Left);
        assert!((compact[0].width - plain[0].width).abs() < 0.25);
        let prefix = shaped("re-").lines(f32::INFINITY, TextAlign::Left)[0].width;
        let wrapped = word.lines(prefix + 0.02, TextAlign::Left);
        assert!(wrapped[0].hyphen);
        assert!((wrapped[0].width - prefix).abs() < 0.25);
        assert!(!word.lines(prefix - 0.05, TextAlign::Left)[0].hyphen);
    }

    #[test]
    #[cfg_attr(not(feature = "hyphenation"), ignore = "needs the hyphenation patterns")]
    fn automatic_hyphens_break_words_at_syllables_only_when_asked() {
        let text = "extraordinary circumstances";
        let auto = shaped_auto(text, "en");
        let lines = auto.lines(55.0, TextAlign::Left);

        assert!(lines[0].hyphen);
        assert!(lines.iter().all(|line| line.width <= 55.01));
        assert!(
            shaped_hyphens(text, "en", Hyphens::Manual)
                .lines(55.0, TextAlign::Left)
                .iter()
                .all(|line| !line.hyphen)
        );
        // An unbroken line draws the same glyphs with and without the possible breaks.
        let drawn = |shaped: &Shaped| {
            let line = &shaped.lines(f32::INFINITY, TextAlign::Left)[0];
            (line.width, shaped.glyphs.iter().filter(|glyph| !glyph.discretionary).count())
        };
        assert_eq!(drawn(&auto), drawn(&shaped(text)));
        assert!(auto.glyphs.iter().any(|glyph| glyph.discretionary));
        assert_eq!(auto.spans[0].text, text);
        // A word the author hyphenated keeps only the author's soft hyphen.
        let manual = shaped_auto("extra\u{ad}ordinary", "en");
        let discretionary: Vec<u32> = manual
            .glyphs
            .iter()
            .filter(|glyph| glyph.discretionary)
            .map(|glyph| glyph.start)
            .collect();
        assert_eq!(discretionary, [5]);
        // A language without patterns breaks nothing and keeps Arabic joined.
        let arabic = "مرحبا بالعالم الجميل";
        let unbroken = shaped_auto(arabic, "ar");
        assert!(unbroken.glyphs.iter().all(|glyph| !glyph.discretionary));
        assert_eq!(drawn(&unbroken), drawn(&shaped(arabic)));
    }

    #[test]
    #[cfg_attr(not(feature = "hyphenation"), ignore = "needs the hyphenation patterns")]
    fn features_reach_the_shaping_that_adds_automatic_hyphens() {
        let tnum: Rc<[Feature]> = Rc::from([Feature { tag: *b"tnum", value: 1 }]);
        let hyphenation = Rc::new(Hyphenation {
            lang: Rc::from("en"),
            exceptions: Rc::new(Exceptions::default()),
        });
        let digits = |features: Option<Rc<[Feature]>>| {
            let shaped = Shaped::new(vec![Span {
                hyphens: Hyphens::Auto,
                hyphenation: Some(hyphenation.clone()),
                features,
                ..span("hyphenation 18 81")
            }]);
            let hyphens = shaped.glyphs.iter().filter(|glyph| glyph.discretionary).count();
            let advances: Vec<f32> = shaped
                .text
                .char_indices()
                .filter(|(_, character)| character.is_ascii_digit())
                .map(|(offset, _)| {
                    shaped
                        .glyphs
                        .iter()
                        .find(|glyph| glyph.start as usize == offset)
                        .unwrap()
                        .advance
                })
                .collect();

            (hyphens, advances)
        };
        let (hyphens, advances) = digits(Some(tnum));

        assert!(hyphens > 0, "the text was not hyphenated");
        assert!(advances.windows(2).all(|pair| pair[0] == pair[1]), "{advances:?}");
        assert!(!digits(None).1.windows(2).all(|pair| pair[0] == pair[1]));
    }

    #[test]
    fn revisits_a_discretionary_boundary_after_wrapping_earlier() {
        let mut span = shaped("mm abcdefghijkl\u{00ad}imnopqrstuvwxyz").spans[0].clone();
        span.face = crate::fonts::fonts().resolve(crate::fonts::Family::HELVETICA, 400.0, false).0;
        span.size = 12.0;
        let wrapped = Shaped::new(vec![span]);

        let lines = wrapped.lines(90.0, TextAlign::Left);
        assert_eq!(&texts(&wrapped, 90.0)[..2], ["mm", "abcdefghijkl\u{00ad}"]);
        assert!(lines[1].hyphen);
        assert!(lines[1].width <= 90.01);
    }

    #[test]
    fn preserved_tabs_advance_to_a_stop_on_each_line() {
        let text = shaped("o\tA\nxx\tA");
        let lines = text.lines(500., TextAlign::Left);
        let expected = shaped("        A").lines(500., TextAlign::Left)[0].width;
        assert_eq!(lines.len(), 2);
        for line in lines {
            assert!((line.width - expected).abs() < 0.01, "{} != {expected}", line.width);
        }
    }

    #[test]
    fn keeps_one_line_when_the_text_fits() {
        let shaped = shaped("Vehicle transportation");
        let lines = shaped.lines(f32::INFINITY, TextAlign::Left);

        assert_eq!(lines.len(), 1);
        assert!(lines[0].width > 80.0 && lines[0].width < 130.0);
    }

    #[test]
    fn breaks_at_spaces_first_fit_and_ignores_trailing_space_in_the_width() {
        let shaped = shaped("alpha beta gamma delta");
        let one_word = shaped.lines(f32::INFINITY, TextAlign::Left)[0].width / 3.0;

        assert_eq!(texts(&shaped, one_word), ["alpha", "beta", "gamma", "delta"]);
        assert!(
            shaped
                .lines(one_word, TextAlign::Left)
                .iter()
                .all(|line| line.width <= one_word + 0.01)
        );
    }

    #[test]
    fn honours_newlines_and_keeps_blank_lines_tall() {
        let shaped = shaped("first\n\nthird");
        let lines = shaped.lines(500.0, TextAlign::Left);

        assert_eq!(texts(&shaped, 500.0), ["first", "", "third"]);
        assert!(lines.iter().all(|line| line.height > 9.0));
        assert_eq!(lines[2].y, lines[0].height + lines[1].height);
    }

    #[test]
    fn breaks_inside_a_word_wider_than_the_line() {
        let shaped = shaped("1HGCM82633A0043521HGCM82633A004352");
        let lines = shaped.lines(60.0, TextAlign::Left);

        assert!(lines.len() > 2);
        assert!(lines.iter().all(|line| line.width <= 60.01));
    }

    #[test]
    fn the_last_kept_line_ends_with_an_ellipsis_that_fits() {
        let paragraph = shaped("A long description that needs three lines at this width");
        let all = paragraph.lines(80.0, TextAlign::Left);
        let kept = paragraph.clamp(all.clone(), 2, TextOverflow::Ellipsis, 80.0);
        assert_eq!(kept.len(), 2);
        assert!(kept[1].width <= 80.01);
        assert!(kept[1].ellipsis);
        assert_eq!(kept[0].glyphs, all[0].glyphs);
    }

    #[test]
    fn text_that_fits_gets_no_ellipsis() {
        let paragraph = shaped("Short");
        let kept = paragraph.clamp(
            paragraph.lines(80.0, TextAlign::Left),
            1,
            TextOverflow::Ellipsis,
            80.0,
        );
        assert!(!kept[0].ellipsis);
    }

    #[test]
    fn the_ellipsis_is_one_glyph_of_the_last_runs_span_after_the_last_word() {
        let mut bold = span(" second part that runs on and on");
        bold.face = crate::fonts::ARCHIVO_SEMIBOLD;
        bold.size = 12.0;
        let paragraph = Shaped::new(vec![span("First part"), bold]);
        let all = paragraph.lines(90.0, TextAlign::Right);
        let kept = paragraph.clamp(all.clone(), 2, TextOverflow::Ellipsis, 90.0);
        let (glyphs, runs, range) = kept[1].content(&paragraph);
        let last = runs.last().expect("an ellipsis run");
        let ellipsis = &glyphs[last.glyphs.clone()];
        let face = crate::fonts::fonts().face(crate::fonts::ARCHIVO_SEMIBOLD);

        assert!(all.len() > 2);
        assert_eq!((last.span, last.face), (1, crate::fonts::ARCHIVO_SEMIBOLD));
        assert_eq!(kept[1].ellipsis_text(), Some("\u{2026}"));
        assert_eq!(ellipsis.len(), 1);
        assert!(face.covers('\u{2026}') && ellipsis[0].advance > 0.0);
        assert_eq!(last.glyphs.end, range.end);
        // No space is left between the last word and the ellipsis, and the line is aligned anew.
        assert!(!glyphs[last.glyphs.start - 1].whitespace);
        assert!((kept[1].x + kept[1].width - 90.0).abs() < 0.01);
        let inked: f32 = glyphs[range].iter().map(|glyph| glyph.advance).sum();
        assert!((inked - kept[1].width).abs() < 0.01);
        assert!(!kept[1].hyphen && kept[1].space_stretch == 0.0);
    }

    #[test]
    fn the_ellipsis_ends_the_line_at_the_paragraphs_end_edge() {
        // A left-to-right paragraph cut in Hebrew, and a right-to-left one cut in Latin.
        let hebrew = "\u{5e9}\u{5dc}\u{5d5}\u{5dd} \u{5e2}\u{5d5}\u{5dc}\u{5dd} \u{5d2}\u{5d3}\u{5d5}\u{5dc}";
        for (text, rtl) in [
            (format!("Hello {hebrew} {hebrew} {hebrew}"), false),
            (format!("{} Hello world again and more words", &hebrew[..8]), true),
        ] {
            let paragraph = shaped(&text);
            let all = paragraph.lines(80.0, TextAlign::Left);
            let kept = paragraph.clamp(all.clone(), 1, TextOverflow::Ellipsis, 80.0);
            let (glyphs, runs, range) = kept[0].content(&paragraph);
            let ellipsis = runs.len() - 1;
            let order = paragraph.reorder_runs(glyphs, runs, &range).expect("a mixed line");
            let edge = if rtl { order.first() } else { order.last() };

            assert!(all.len() > 1 && kept[0].ellipsis, "{text}");
            assert_eq!(
                runs[ellipsis - 1].level.is_rtl(),
                !rtl,
                "{text} is cut in the other direction"
            );
            assert_eq!(runs[ellipsis].level.is_rtl(), rtl, "{text}");
            assert_eq!(edge, Some(&ellipsis), "{text}: {order:?}");
        }
    }

    #[test]
    fn clipping_drops_the_lines_past_the_last_without_an_ellipsis() {
        let paragraph = shaped("A long description that needs three lines at this width");
        let all = paragraph.lines(80.0, TextAlign::Left);
        let kept = paragraph.clamp(all.clone(), 2, TextOverflow::Clip, 80.0);

        assert_eq!(kept.len(), 2);
        assert!(kept.iter().all(|line| !line.ellipsis && line.ellipsis_text().is_none()));
        assert!(kept[1].clamped && !kept[0].clamped);
        assert!(all.iter().all(|line| !line.clamped));
        assert_eq!(kept[1].glyphs, all[1].glyphs);
        assert_eq!(kept[1].width, all[1].width);
        assert_eq!(
            paragraph.clamp(all.clone(), 1000, TextOverflow::Ellipsis, 80.0).len(),
            all.len()
        );
    }

    #[test]
    fn a_hyphen_at_the_cut_gives_way_to_the_ellipsis() {
        let paragraph = shaped("mm abcdefghijkl\u{00ad}imnopqrstuvwxyz and more words");
        let all = paragraph.lines(80.0, TextAlign::Left);
        let at = all.iter().position(|line| line.hyphen).expect("a hyphenated line");
        let kept = paragraph.clamp(all.clone(), at as u16 + 1, TextOverflow::Ellipsis, 80.0);
        let last = &kept[at];
        let (glyphs, runs, _) = last.content(&paragraph);
        let before = runs.last().expect("an ellipsis run").glyphs.start - 1;

        assert!(last.ellipsis && !last.hyphen && last.width <= 80.01);
        assert!(!glyphs[before].discretionary && !glyphs[before].whitespace);
    }

    #[test]
    fn aligns_and_justifies_inside_the_width() {
        let shaped = shaped("alpha beta gamma delta epsilon");
        let right = shaped.lines(90.0, TextAlign::Right);
        let justified = shaped.lines(90.0, TextAlign::Justify);

        assert!(right.iter().all(|line| (line.x + line.width - 90.0).abs() < 0.01));
        assert!(justified[0].space_stretch > 0.0);
        assert_eq!(justified.last().map(|line| line.space_stretch), Some(0.0));
    }

    /// The text of an HTML fixture: everything outside tags, style and script blocks.
    fn html_text(html: &str) -> String {
        let mut text = String::new();
        let mut rest = html;
        while let Some(open) = rest.find('<') {
            text.push_str(&rest[..open]);
            rest = &rest[open..];
            let close = if rest.starts_with("<style") {
                "</style>"
            } else if rest.starts_with("<script") {
                "</script>"
            } else {
                ">"
            };
            rest = rest.find(close).map_or("", |end| &rest[end + close.len()..]);
            text.push(' ');
        }
        text.push_str(rest);
        text
    }

    fn json_strings(value: &serde_json::Value, strings: &mut Vec<String>) {
        match value {
            serde_json::Value::String(text) => strings.push(text.clone()),
            serde_json::Value::Array(items) => {
                items.iter().for_each(|item| json_strings(item, strings));
            }
            serde_json::Value::Object(fields) => {
                fields.values().for_each(|field| json_strings(field, strings));
            }
            _ => {}
        }
    }

    #[test]
    fn glyph_control_flag_matches_recomputation() {
        let documents = [
            include_str!("../../../../spec/fixtures/invoice.document.json"),
            include_str!("../../../../spec/fixtures/lease.document.json"),
            include_str!("../../../../spec/fixtures/verified.document.json"),
            include_str!("../../../../spec/fixtures/defects.document.json"),
        ];
        let pages = [
            include_str!(
                "../../../../bench/fidelity/fixtures/html/borders-radius-backgrounds.html"
            ),
            include_str!("../../../../bench/fidelity/fixtures/html/floats.html"),
            include_str!("../../../../bench/fidelity/fixtures/html/inline-image.html"),
            include_str!("../../../../bench/fidelity/fixtures/html/inline-svg.html"),
            include_str!("../../../../bench/fidelity/fixtures/html/justify-hyphenate.html"),
            include_str!("../../../../bench/fidelity/fixtures/html/lists-nested.html"),
            include_str!("../../../../bench/fidelity/fixtures/html/margin-boxes.html"),
            include_str!("../../../../bench/fidelity/fixtures/html/mixed-font-baseline.html"),
            include_str!("../../../../bench/fidelity/fixtures/html/rtl-arabic-hebrew.html"),
            include_str!("../../../../bench/fidelity/fixtures/html/table-auto-widths.html"),
            include_str!("../../../../bench/fidelity/fixtures/html/table-page-break.html"),
            include_str!("../../../../bench/fidelity/fixtures/html/table-rowspan.html"),
        ];
        let mut corpus: Vec<String> = [
            // The text of the perf cases (crates/pressjet-engine/examples/speed.rs).
            "The carrier shall deliver the goods in the condition received, and any claim for \
             loss or damage must be made in writing within nine months of delivery, with the bill \
             of lading and the invoice attached. Charges not paid within thirty days carry \
             interest at the rate stated.",
            "Freight charge 42, pallet and handling",
            // Control characters, tabs, line breaks and bidi controls.
            "tab\there\r\nand a bell \u{7} and nul \u{0} and delete \u{7f}\u{85}end",
            "line one\nline two\n\n\nline five\u{2028}separated",
            "\u{200e}marked\u{200f} \u{061c}x\u{202a}embedded\u{202c}\u{202b}נא\u{202c}\u{202d}o\u{202e}r",
            "\u{2066}isolate\u{2069}\u{2067}עברית\u{2069}\u{2068}first strong\u{2069}",
            // Combining marks and multi-codepoint clusters.
            "e\u{301}cole nai\u{308}ve Z\u{335}\u{30f}a\u{334}\u{351}l\u{336}\u{306}g\u{337}o",
            "\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467} \u{1f1ea}\u{1f1f8} 1\u{fe0f}\u{20e3}",
            // Soft hyphens, also next to controls and at the edges.
            "\u{ad}re\u{ad}make con\u{ad}\u{ad}trol\u{ad}\nsoft\u{ad}\thyphen\u{ad}",
            "hyphen\u{ad}ation super\u{ad}cali\u{ad}fragi\u{ad}listic\u{ad}expi\u{ad}ali\u{ad}docious",
            // Right-to-left and mixed-direction text.
            "Invoice (42) مرحبا بالعالم، هذه فقرة\tقصيرة 123 שלום עולם",
            "بببببببببببب\u{ad}ببببببب \u{0651}\u{064e}ـــ لا إله",
            "שָׁלוֹם\u{5b0}\u{5b8} RTL\u{200f}\u{0}\u{9}mixed",
            // Other scripts, set in fallback faces.
            "日本語のテキスト 中文 한국어 ไทย हिन्दी Ελληνικά Русский",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect();
        for document in documents {
            let value = serde_json::from_str(document).expect("a corpus document is JSON");
            json_strings(&value, &mut corpus);
        }
        corpus.extend(pages.into_iter().map(html_text));

        // What painting computed for every glyph before the flag existed.
        let recomputed = |shaped: &Shaped, glyph: &super::Glyph| {
            shaped.text[glyph.start as usize..glyph.end as usize]
                .chars()
                .next()
                .is_none_or(super::invisible_control)
        };
        let mut checked = 0usize;
        let mut controls = 0usize;
        let wraps = [TextWrap::Wrap, TextWrap::Pretty, TextWrap::Balance];
        for text in &corpus {
            let shaped = shaped(text);
            for glyph in &shaped.glyphs {
                assert_eq!(
                    glyph.control,
                    recomputed(&shaped, glyph),
                    "{text:?} at {}",
                    glyph.start
                );
                checked += 1;
                controls += usize::from(glyph.control);
            }
            for (width, wrap) in [f32::INFINITY, 200.0, 60.0, 15.0]
                .into_iter()
                .flat_map(|width| wraps.map(|wrap| (width, wrap)))
            {
                let lines = shaped.lines_wrapped(width, TextAlign::Justify, wrap, &[], 0.0);
                let mut end = 0;
                for line in &lines {
                    assert!(
                        line.glyphs.start == end && !line.glyphs.is_empty(),
                        "{text:?} breaks {wrap:?} into lines that skip or repeat glyphs"
                    );
                    end = line.glyphs.end;
                }
                assert_eq!(end, shaped.glyphs.len(), "{text:?} loses glyphs at {width} {wrap:?}");
                for line in lines {
                    let (glyphs, _, range) = line.content(&shaped);
                    for glyph in &glyphs[range] {
                        assert_eq!(
                            glyph.control,
                            recomputed(&shaped, glyph),
                            "{text:?} at {} on a line {width} wide",
                            glyph.start
                        );
                        checked += 1;
                    }
                }
            }
        }
        assert!(checked > 10_000, "the corpus shapes to {checked} glyphs");
        assert!(controls > 20, "the corpus has {controls} control glyphs");
    }
}
