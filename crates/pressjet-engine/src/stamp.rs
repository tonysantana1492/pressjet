//! Stamping: images, text and a watermark painted onto an unsigned PDF, in boxes measured on
//! the page as `rasterize` draws it.

mod source;
#[cfg(test)]
mod tests;

use std::fmt;

use crate::limits::Limits;

pub const MAX_STAMP_PDF_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_STAMP_IMAGES: usize = 32;
pub const MAX_STAMP_IMAGE_BYTES: usize = 128 * 1024;
pub const MAX_STAMP_IMAGE_PIXELS: u64 = 1_000_000;
pub const MAX_STAMP_MARKS: usize = 256;
pub const MAX_WATERMARK_CHARS: usize = 24;

/// What a mark paints: the image at this index of the request, or this text.
#[derive(Clone, Debug, PartialEq)]
pub enum StampContent {
    Image(usize),
    Text(String),
}

/// One-based page; a box in points from the top-left of the page as `rasterize` draws it.
#[derive(Clone, Debug, PartialEq)]
pub struct StampMark {
    pub page: usize,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub content: StampContent,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct StampRequest<'a> {
    pub images: &'a [&'a [u8]],
    pub marks: &'a [StampMark],
    pub watermark: Option<&'a str>,
}

/// A refusal to stamp.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StampError {
    InvalidPdf,
    SignedPdf,
    FormFields,
    UnsupportedPage,
    InvalidRequest,
    InvalidMark,
    InvalidImage,
    LimitExceeded,
    WriteFailed,
}

impl fmt::Display for StampError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::InvalidPdf => "Invalid PDF",
            Self::SignedPdf => "Stamping needs an unsigned PDF",
            Self::FormFields => "Flatten the form fields before stamping",
            Self::UnsupportedPage => "A page cannot be stamped consistently with its preview",
            Self::InvalidRequest => "Send at least one mark or a watermark",
            Self::InvalidMark => {
                "A mark falls outside its page, is too small or its text does not fit"
            }
            Self::InvalidImage => "A stamp image is not a PNG within the limits",
            Self::LimitExceeded => "Stamp budget exceeded",
            Self::WriteFailed => "Unable to write the stamped PDF",
        })
    }
}

impl std::error::Error for StampError {}

/// Puts the marks and the watermark of `request` on `pdf`, which must be unsigned and have no
/// form fields.
pub fn stamp(
    pdf: &[u8],
    request: &StampRequest<'_>,
    limits: &Limits,
) -> Result<Vec<u8>, StampError> {
    let source = source::load(pdf, limits)?;
    if request.marks.is_empty() && request.watermark.is_none() {
        return Err(StampError::InvalidRequest);
    }
    if request.marks.len() > MAX_STAMP_MARKS || request.images.len() > MAX_STAMP_IMAGES {
        return Err(StampError::LimitExceeded);
    }
    check_marks(request, &source)?;
    todo!("painting arrives with the next task")
}

fn check_marks(request: &StampRequest<'_>, source: &source::Source) -> Result<(), StampError> {
    for mark in request.marks {
        let page = mark
            .page
            .checked_sub(1)
            .and_then(|index| source.pages.get(index))
            .ok_or(StampError::InvalidMark)?;
        let numbers = [mark.x, mark.y, mark.width, mark.height];
        let inside = numbers.iter().all(|value| value.is_finite())
            && mark.width > 0.0
            && mark.height > 0.0
            && mark.x >= 0.0
            && mark.y >= 0.0
            && mark.x + mark.width <= page.width + 0.01
            && mark.y + mark.height <= page.height + 0.01;
        let image_exists = match mark.content {
            StampContent::Image(index) => index < request.images.len(),
            StampContent::Text(_) => true,
        };
        if !inside || !image_exists {
            return Err(StampError::InvalidMark);
        }
    }
    Ok(())
}
