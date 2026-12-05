//! Stamping: images, text and a watermark painted onto an unsigned PDF, in boxes measured on
//! the page as `rasterize` draws it.

pub(crate) mod image;
mod paint;
pub(crate) mod source;
#[cfg(test)]
pub(crate) mod tests;
mod unicode;

use std::fmt;

use crate::envelope::valid_signing_name;
use crate::limits::Limits;

pub(crate) const MAX_STAMP_PDF_BYTES: usize = 16 * 1024 * 1024;
pub(crate) const MAX_STAMP_IMAGES: usize = 32;
const MAX_STAMP_IMAGE_BYTES: usize = 128 * 1024;
pub(crate) const MAX_STAMP_IMAGE_PIXELS: u64 = 1_000_000;
const MAX_STAMP_MARKS: usize = 256;
const MAX_WATERMARK_CHARS: usize = 24;

/// What a mark paints: the image at this index of the request, or this text.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum StampContent {
    Image(usize),
    Text(String),
    Unicode(String),
    Ink(crate::envelope::cloud_fields::SignatureDrawing),
}

/// One-based page; a box in points from the top-left of the page as `rasterize` draws it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct StampMark {
    pub page: usize,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub content: StampContent,
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct StampRequest<'a> {
    pub images: &'a [&'a [u8]],
    pub marks: &'a [StampMark],
    pub watermark: Option<&'a str>,
}

/// A refusal to stamp.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum StampError {
    InvalidPdf,
    SignedPdf,
    FormFields,
    UnsupportedPage,
    InvalidRequest,
    InvalidMark,
    InvalidWatermark,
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
            Self::InvalidWatermark => {
                "The watermark label must be 1 to 24 Latin-1 characters without leading or trailing spaces"
            }
            Self::InvalidImage => "A stamp image is not a PNG within the limits",
            Self::LimitExceeded => "Stamp budget exceeded",
            Self::WriteFailed => "Unable to write the stamped PDF",
        })
    }
}

impl std::error::Error for StampError {}

/// Paints signing marks or a void watermark on an unsigned PDF within the supplied image limits.
pub(crate) fn stamp_with(
    pdf: &[u8],
    request: &StampRequest<'_>,
    limits: &Limits,
    max_pdf_bytes: usize,
    max_images: usize,
    image_pixels: u64,
) -> Result<Vec<u8>, StampError> {
    let source = source::load(pdf, limits, max_pdf_bytes)?;
    if request.marks.is_empty() && request.watermark.is_none() {
        return Err(StampError::InvalidRequest);
    }
    if request.marks.len() > MAX_STAMP_MARKS || request.images.len() > max_images {
        return Err(StampError::LimitExceeded);
    }
    if let Some(label) = request.watermark
        && (!valid_signing_name(label) || label.chars().count() > MAX_WATERMARK_CHARS)
    {
        return Err(StampError::InvalidWatermark);
    }
    check_marks(request, &source)?;
    let source::Source { mut document, pages } = source;

    let mut pixels_left = image_pixels;
    let mut images = Vec::with_capacity(request.images.len());
    for (index, png) in request.images.iter().enumerate() {
        let used = request.marks.iter().any(|mark| mark.content == StampContent::Image(index));
        images.push(if used {
            Some(image::embed(&mut document, png, &mut pixels_left)?)
        } else {
            image::decode(png, &mut pixels_left)?;
            None
        });
    }
    let mut unicode_forms = unicode::forms(&mut document, request.marks, limits)?.into_iter();
    let mut forms = vec![Vec::new(); pages.len()];
    for mark in request.marks {
        let index = mark.page - 1;
        let form = match &mark.content {
            StampContent::Image(image) => {
                let picture = images.get(*image).and_then(Option::as_ref);
                let picture = picture.ok_or(StampError::InvalidMark)?;
                image_form(&mut document, picture, mark.width, mark.height)
            }
            StampContent::Text(text) => {
                paint::text_form(&mut document, mark.width, mark.height, text)
            }
            StampContent::Unicode(_) => unicode_forms.next().ok_or(StampError::InvalidMark)?,
            StampContent::Ink(drawing) => {
                paint::ink_form(&mut document, mark.width, mark.height, drawing)
            }
        };
        forms[index].push((form, paint::placement(&pages[index], mark.x, mark.y, mark.height)));
    }
    if let Some(label) = request.watermark {
        for (page, forms) in pages.iter().zip(&mut forms) {
            let form = paint::watermark_form(&mut document, page.width, page.height, label);
            forms.push((form, paint::placement(page, 0.0, 0.0, page.height)));
        }
    }
    for (page, forms) in pages.iter().zip(&forms) {
        if !forms.is_empty() {
            paint::append(&mut document, page.id, forms)?;
        }
    }

    let mut bytes = Vec::new();
    document.save_to(&mut bytes).map_err(|_| StampError::WriteFailed)?;
    if bytes.len() > limits.maximum_response_bytes {
        return Err(StampError::LimitExceeded);
    }
    Ok(bytes)
}

/// A form of the box's size holding the image scaled to fit it, centred.
fn image_form(
    document: &mut lopdf::Document,
    picture: &image::Embedded,
    width: f32,
    height: f32,
) -> lopdf::ObjectId {
    let (image_width, image_height) = (picture.width as f32, picture.height as f32);
    let scale = (width / image_width).min(height / image_height);
    let (drawn_width, drawn_height) = (image_width * scale, image_height * scale);
    let mut content = String::from("q ");
    for value in [
        drawn_width,
        0.0,
        0.0,
        drawn_height,
        (width - drawn_width) / 2.0,
        (height - drawn_height) / 2.0,
    ] {
        paint::push_number(&mut content, value);
    }
    content.push_str("cm /Im Do Q\n");
    let resources = lopdf::dictionary! { "XObject" => lopdf::dictionary! { "Im" => picture.id } };
    paint::form(document, width, height, resources, content.into_bytes())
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
        let content_fits = match &mark.content {
            StampContent::Image(index) => *index < request.images.len(),
            StampContent::Text(text) => {
                valid_signing_name(text)
                    && mark.width >= 44.0
                    && mark.height >= 20.0
                    && paint::text_fits(mark.width, text.chars().count())
            }
            StampContent::Unicode(_) => mark.width >= 44.0 && mark.height >= 20.0,
            StampContent::Ink(drawing) => {
                drawing.valid() && mark.width >= 44.0 && mark.height >= 20.0
            }
        };
        if !inside || !content_fits {
            return Err(StampError::InvalidMark);
        }
    }
    Ok(())
}
