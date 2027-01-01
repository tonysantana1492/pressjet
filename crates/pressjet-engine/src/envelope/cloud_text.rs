//! Metrics and font selection for text the Cloud service commits to paint.

use crate::fonts::{Family, font_families, fonts};
use crate::layout::style::{Color, Hyphens, TextAlign};
use crate::layout::text::{Shaped, Span};

use super::fields::valid_signing_name;
use super::rules::plain_text;

const MIN_SIZE: f32 = 6.0;
const MAX_SIZE: f32 = 12.0;
pub(crate) const SIDE_PADDING: f32 = 6.0;

fn acceptable(text: &str) -> bool {
    !text.is_empty()
        && text == text.trim()
        && text.chars().count() <= 64
        && plain_text(text)
        && !text.contains(['\u{2028}', '\u{2029}'])
}

fn shape(text: &str, family: &str) -> Option<Shaped> {
    let faces = fonts();
    let family = Family::from_name(family)?;
    let (face, slanted) = faces.resolve(family, 400.0, false);
    if !text.chars().all(|character| faces.face_for(face, character).is_some()) {
        return None;
    }
    let shaped = Shaped::new(vec![Span {
        generated: None,
        text: text.to_owned(),
        face,
        slanted,
        requested_weight: 400.0,
        size: MIN_SIZE,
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
        decoration: Default::default(),
        href: None,
        lang: None,
        hyphens: Hyphens::Manual,
        hyphenation: None,
        features: None,
        pixel_metrics: false,
        print_advances: false,
    }]);
    (!shaped.glyphs.is_empty() && shaped.glyphs.iter().all(|glyph| glyph.id != 0)).then_some(shaped)
}

fn font_and_shape(text: &str) -> Option<(String, Shaped)> {
    if !acceptable(text) {
        return None;
    }
    font_families()
        .into_iter()
        .find_map(|family| shape(text, &family).map(|shaped| (family, shaped)))
}

/// The family name to use in native PDF layouts for the text, including on completion receipts.
pub(crate) fn font(text: &str) -> Option<String> {
    font_and_shape(text).map(|(family, _)| family)
}

/// Choose a size that keeps the shaped line inside its padded stamp box.
pub(crate) fn fitted_style(text: &str, width: f32, height: f32) -> Option<(String, f32)> {
    let (family, shaped) = font_and_shape(text)?;
    let lines = shaped.lines(f32::INFINITY, TextAlign::Left);
    let [line] = lines.as_slice() else { return None };
    if line.width <= 0.0 || line.height <= 0.0 {
        return None;
    }
    let horizontal = (width - SIDE_PADDING * 2.0 - 0.1) / line.width;
    let vertical = (height - 2.0) / line.height;
    let size = (MIN_SIZE * horizontal.min(vertical)).min(MAX_SIZE);
    (size >= MIN_SIZE).then_some((family, size))
}

pub(crate) fn fits(text: &str, width: f32, height: f32) -> bool {
    if valid_signing_name(text) {
        width - SIDE_PADDING * 2.0 >= MIN_SIZE * 1.1 * text.chars().count() as f32
    } else {
        fitted_style(text, width, height).is_some()
    }
}
