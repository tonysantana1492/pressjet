//! First-fit breaking: each line takes as many glyphs as the width allows.

use super::{Chosen, Opportunity};
use crate::layout::text::Glyph;

/// Chooses where the line starting at glyph `start` ends, no wider than `limit`.
///
/// `next_break` indexes the first break opportunity that may still apply and is advanced past
/// the ones the line consumes, so a walk over the lines never rescans earlier opportunities.
pub(in crate::layout) fn next(
    glyphs: &[Glyph],
    breaks: &[Opportunity],
    start: usize,
    limit: f32,
    next_break: &mut usize,
) -> Chosen {
    let mut advance = 0.0;
    let mut inked = 0.0;
    let mut last_break = None;
    for (cursor, glyph) in glyphs.iter().enumerate().skip(start) {
        let next_advance =
            advance + if glyph.discretionary { 0.0 } else { glyph.advance_at(advance) };
        let next_inked = if glyph.hangs() || glyph.discretionary { inked } else { next_advance };
        if next_inked > limit && cursor > start && glyphs[cursor - 1].start != glyph.start {
            if let Some((end, width, hyphen, resume)) = last_break {
                *next_break = resume;
                return Chosen { end, inked: width, broken_word: false, hyphen };
            }
            return Chosen { end: cursor, inked, broken_word: true, hyphen: false };
        }
        advance = next_advance;
        inked = next_inked;

        let end = cursor + 1;
        while breaks.get(*next_break).is_some_and(|opportunity| opportunity.glyph < end) {
            *next_break += 1;
        }
        if let Some(opportunity) = breaks.get(*next_break).filter(|b| b.glyph == end) {
            if opportunity.mandatory {
                *next_break += 1;
                return Chosen { end, inked, broken_word: false, hyphen: false };
            }
            let width = if opportunity.hyphen { advance + glyph.advance } else { inked };
            if width <= limit && (!opportunity.hyphen || inked > 0.0) {
                last_break = Some((end, width, opportunity.hyphen, *next_break + 1));
            }
        }
    }
    Chosen { end: glyphs.len(), inked, broken_word: false, hyphen: false }
}
