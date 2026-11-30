//! Text shaping and line breaking.
//!
//! A text block is shaped once with rustybuzz; breaking it into lines for a given width is then a
//! walk over the shaped glyphs. Lines break at Unicode line-break opportunities, first fit, and a
//! word wider than the line breaks between its characters. The tallest run sets the line
//! height, and the baseline sits half the leading and one ascent below the top, as in CSS.

use std::ops::Range;
use std::rc::Rc;

use unicode_bidi::{BidiClass, BidiInfo, Level, bidi_class};
use unicode_linebreak::{BreakOpportunity, linebreaks};

use crate::fonts::{FaceId, fonts};
use crate::layout::style::{Color, TextAlign};

/// A stretch of text with one appearance.
#[derive(Clone, Debug, PartialEq)]
pub struct Span {
    pub text: String,
    pub face: FaceId,
    /// Drawn slanted because the family has no italic face.
    pub slanted: bool,
    /// The weight the style asked for, which the face may only approximate.
    pub requested_weight: f32,
    pub size: f32,
    pub color: Color,
    /// Overrides the color alpha when present.
    pub opacity: Option<f32>,
    pub letter_spacing: f32,
    pub line_height: Option<f32>,
    pub background: Option<Color>,
    pub decoration: Decoration,
    pub href: Option<Rc<str>>,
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
    pub discretionary: bool,
}

/// Consecutive glyphs of one span set in one face.
#[derive(Clone, Debug)]
pub struct Run {
    pub span: usize,
    pub face: FaceId,
    pub glyphs: Range<usize>,
    pub level: Level,
}

/// A place where a line may end: after glyph `glyph`, always or only when the line is full.
#[derive(Clone, Copy, Debug)]
struct Break {
    glyph: usize,
    mandatory: bool,
    hyphen: bool,
}

pub struct Shaped {
    pub text: String,
    pub spans: Vec<Span>,
    pub glyphs: Vec<Glyph>,
    pub runs: Vec<Run>,
    breaks: Vec<Break>,
    paragraphs: Vec<unicode_bidi::ParagraphInfo>,
}

#[derive(Clone, Debug)]
pub struct Line {
    pub glyphs: Range<usize>,
    /// Position inside the text box; `x` already includes the alignment.
    pub x: f32,
    pub y: f32,
    /// The advance without the whitespace that ends the line.
    pub width: f32,
    pub height: f32,
    pub ascent: f32,
    /// Extra advance given to each space when the line is justified.
    pub space_stretch: f32,
    /// Whether the line ends inside a word because the word alone is wider than the line.
    pub broken_word: bool,
    pub hyphen: bool,
}

impl Shaped {
    pub fn new(spans: Vec<Span>) -> Shaped {
        let fonts = fonts();
        let mut text = String::new();
        let mut glyphs = Vec::new();
        let mut runs = Vec::new();
        let mut base = 0usize;

        for span in &spans {
            text.push_str(&span.text);
        }
        let bidi =
            (!text.is_ascii() && text.chars().any(needs_bidi)).then(|| BidiInfo::new(&text, None));
        let default = Level::ltr();

        for (index, span) in spans.iter().enumerate() {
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
                    &span.text[range.clone()],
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

            for (offset, character) in span.text.char_indices() {
                let level = bidi.as_ref().map_or(default, |info| info.levels[base + offset]);

                if character == '\u{00ad}' {
                    if let Some(segment) = current.take() {
                        flush(segment_start..offset, segment, &mut glyphs, &mut runs);
                    }
                    segment_start = offset + character.len_utf8();
                    let first = glyphs.len();
                    let face = fonts.face_for(span.face, '-').unwrap_or(span.face);
                    shape_segment("-", base + offset, face, span, level, None, &mut glyphs);
                    glyphs[first].end = (base + segment_start) as u32;
                    glyphs[first].discretionary = true;
                    runs.push(Run { span: index, face, glyphs: first..glyphs.len(), level });
                    continue;
                }

                let face = if invisible_control(character) {
                    span.face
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
                flush(segment_start..span.text.len(), segment, &mut glyphs, &mut runs);
            }
            base += span.text.len();
        }

        let breaks = find_breaks(&text, &glyphs);
        let paragraphs = bidi.map_or_else(Vec::new, |info| info.paragraphs);

        Shaped { text, spans, glyphs, runs, breaks, paragraphs }
    }

    /// The height and ascent of a line holding these glyphs.
    fn metrics(&self, glyphs: &Range<usize>) -> (f32, f32) {
        let fonts = fonts();
        let mut height = 0f32;
        let mut ascent = 0f32;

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
            let natural = (face.line_gap + face.ascent - face.descent) * span.size;
            let line_height = span.line_height.unwrap_or(natural);
            // As in CSS, the leading (the line height less the glyphs' ascent and descent) is
            // shared equally above and below the glyphs.
            let leading = line_height - (face.ascent - face.descent) * span.size;

            height = height.max(line_height);
            ascent = ascent.max(leading / 2.0 + face.ascent * span.size);
        }

        (height, ascent)
    }

    /// Breaks the text into lines no wider than `width` and positions them.
    pub fn lines(&self, width: f32, align: TextAlign) -> Vec<Line> {
        if self.runs.is_empty() {
            return Vec::new();
        }

        let mut lines = Vec::new();
        let mut start = 0usize;
        let mut cursor = 0usize;
        // The width up to `cursor`, and up to its last glyph that is not whitespace.
        let mut advance = 0f32;
        let mut inked = 0f32;
        let mut last_break: Option<(usize, f32, bool, usize)> = None;
        let mut next_break = 0usize;
        let limit = width + 0.01;

        let close = |range: Range<usize>,
                     width: f32,
                     broken_word: bool,
                     hyphen: bool,
                     lines: &mut Vec<Line>| {
            let (height, ascent) = self.metrics(&range);

            lines.push(Line {
                glyphs: range,
                x: 0.0,
                y: 0.0,
                width,
                height,
                ascent,
                space_stretch: 0.0,
                broken_word,
                hyphen,
            });
        };

        while cursor < self.glyphs.len() {
            let glyph = self.glyphs[cursor];
            let discretionary = glyph.discretionary;
            let next_advance = advance + if discretionary { 0.0 } else { glyph.advance };
            let next_inked = if glyph.whitespace || discretionary { inked } else { next_advance };

            if next_inked > limit && cursor > start && self.glyphs[cursor - 1].start != glyph.start
            {
                // The line is full: end it at the last opportunity, or inside the word if none.
                let (end, line_width, hyphen, resume_break) =
                    last_break.unwrap_or((cursor, inked, false, next_break));

                close(start..end, line_width, last_break.is_none(), hyphen, &mut lines);
                start = end;
                cursor = end;
                // A discretionary break that could not fit on this line may fit on the next.
                next_break = resume_break;
                advance = 0.0;
                inked = 0.0;
                last_break = None;

                continue;
            }

            advance = next_advance;
            inked = next_inked;
            cursor += 1;

            while next_break < self.breaks.len() && self.breaks[next_break].glyph < cursor {
                next_break += 1;
            }

            if let Some(opportunity) =
                self.breaks.get(next_break).filter(|opportunity| opportunity.glyph == cursor)
            {
                if opportunity.mandatory {
                    close(start..cursor, inked, false, false, &mut lines);
                    start = cursor;
                    advance = 0.0;
                    inked = 0.0;
                    last_break = None;
                } else {
                    let line_width =
                        if opportunity.hyphen { advance + glyph.advance } else { inked };
                    if line_width <= limit && (!opportunity.hyphen || inked > 0.0) {
                        last_break = Some((cursor, line_width, opportunity.hyphen, next_break + 1));
                    }
                }
            }
        }

        if start < self.glyphs.len() {
            close(start..self.glyphs.len(), inked, false, false, &mut lines);
        }

        let mut y = 0.0;
        let count = lines.len();

        for (index, line) in lines.iter_mut().enumerate() {
            let free = (width - line.width).max(0.0);

            line.y = y;
            y += line.height;

            if !width.is_finite() {
                continue;
            }

            match align {
                TextAlign::Left => {}
                TextAlign::Center => line.x = free * 0.5,
                TextAlign::Right => line.x = free,
                TextAlign::Justify => {
                    let ends_paragraph = index + 1 == count || self.ends_with_newline(&line.glyphs);
                    let spaces = self.inner_spaces(&line.glyphs);

                    if !ends_paragraph && spaces > 0 {
                        line.space_stretch = free / spaces as f32;
                    }
                }
            }
        }

        lines
    }

    pub(super) fn reorder_runs(&self, glyphs: &Range<usize>) -> Option<Vec<usize>> {
        if self.paragraphs.is_empty() || glyphs.is_empty() {
            return None;
        }
        let offset = self.glyphs[glyphs.start].start as usize;
        let paragraph =
            self.paragraphs.get(self.paragraphs.partition_point(|p| p.range.end <= offset))?;
        let start = self.runs.partition_point(|run| run.glyphs.end <= glyphs.start);
        let end = self.runs.partition_point(|run| run.glyphs.start < glyphs.end);
        let whitespace =
            self.glyphs[glyphs.clone()].iter().rev().take_while(|glyph| glyph.whitespace).count();
        let trailing_start = glyphs.end - whitespace;
        let levels = self.runs[start..end]
            .iter()
            .map(|run| {
                if run.glyphs.start.max(glyphs.start) >= trailing_start {
                    paragraph.level
                } else {
                    run.level
                }
            })
            .collect::<Vec<_>>();
        Some(BidiInfo::reorder_visual(&levels).into_iter().map(|run| start + run).collect())
    }

    fn ends_with_newline(&self, glyphs: &Range<usize>) -> bool {
        glyphs.end > glyphs.start
            && self.text.as_bytes()[self.glyphs[glyphs.end - 1].start as usize] == b'\n'
    }

    /// The spaces of a line that are followed by more ink, which is where justification stretches.
    fn inner_spaces(&self, glyphs: &Range<usize>) -> usize {
        let Some(last_inked) = glyphs
            .clone()
            .rev()
            .find(|index| !self.glyphs[*index].whitespace && !self.glyphs[*index].discretionary)
        else {
            return 0;
        };

        (glyphs.start..last_inked).filter(|index| self.glyphs[*index].whitespace).count()
    }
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
    let shaped = fonts().shape_run(face_id, text, level.is_rtl(), context);
    let scale = span.size / face.units_per_em;
    let infos = shaped.glyph_infos();
    let positions = shaped.glyph_positions();
    let first = glyphs.len();

    for (info, position) in infos.iter().zip(positions) {
        let start = info.cluster as usize;
        let character = text[start..].chars().next().unwrap_or(' ');
        let control = invisible_control(character);

        glyphs.push(Glyph {
            id: info.glyph_id as u16,
            advance: if control {
                0.0
            } else {
                position.x_advance as f32 * scale + span.letter_spacing
            },
            x_offset: position.x_offset as f32 * scale,
            y_offset: position.y_offset as f32 * scale,
            start: (base + start) as u32,
            end: 0,
            whitespace: character.is_whitespace(),
            discretionary: false,
        });
    }

    // Line breaking uses logical order. Keep the shaper's order within each cluster.
    if level.is_rtl() {
        glyphs[first..].sort_by_key(|glyph| glyph.start);
    }
    let mut end = (base + text.len()) as u32;
    for cluster in glyphs[first..].chunk_by_mut(|a, b| a.start == b.start).rev() {
        for glyph in cluster.iter_mut() {
            glyph.end = end;
        }
        end = cluster[0].start;
    }
}

/// Maps the Unicode break opportunities of the text onto glyph positions.
fn find_breaks(text: &str, glyphs: &[Glyph]) -> Vec<Break> {
    let mut breaks = Vec::new();
    let mut glyph = 0usize;

    for (offset, opportunity) in linebreaks(text) {
        if offset >= text.len() && opportunity != BreakOpportunity::Mandatory {
            continue;
        }

        while glyph < glyphs.len() && (glyphs[glyph].start as usize) < offset {
            glyph += 1;
        }

        let mandatory = opportunity == BreakOpportunity::Mandatory && offset < text.len();

        if glyph > 0 && (glyph < glyphs.len() || mandatory) {
            let hyphen = text[..offset].ends_with('\u{00ad}');
            breaks.push(Break { glyph, mandatory, hyphen });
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

#[cfg(test)]
mod tests {
    use super::{Decoration, Shaped, Span};
    use crate::fonts::ARCHIVO_REGULAR;
    use crate::layout::style::{Color, TextAlign};

    fn shaped(text: &str) -> Shaped {
        Shaped::new(vec![Span {
            text: text.to_owned(),
            face: ARCHIVO_REGULAR,
            slanted: false,
            requested_weight: 400.0,
            decoration: Decoration::default(),
            size: 10.0,
            color: Color::BLACK,
            opacity: None,
            letter_spacing: 0.0,
            line_height: None,
            background: None,
            href: None,
        }])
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

    #[test]
    fn mixed_direction_runs_keep_numeric_order_and_arabic_joining() {
        let mixed = shaped("Invoice (42) مرحبا");
        let line = &mixed.lines(f32::INFINITY, TextAlign::Left)[0];
        assert!(mixed.reorder_runs(&line.glyphs).is_some());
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
    fn aligns_and_justifies_inside_the_width() {
        let shaped = shaped("alpha beta gamma delta epsilon");
        let right = shaped.lines(90.0, TextAlign::Right);
        let justified = shaped.lines(90.0, TextAlign::Justify);

        assert!(right.iter().all(|line| (line.x + line.width - 90.0).abs() < 0.01));
        assert!(justified[0].space_stretch > 0.0);
        assert_eq!(justified.last().map(|line| line.space_stretch), Some(0.0));
    }
}
