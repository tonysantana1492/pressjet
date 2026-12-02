//! Stamping: images, text and a watermark painted onto an unsigned PDF, in boxes measured on
//! the page as `rasterize` draws it.

pub(crate) mod image;
mod paint;
pub(crate) mod source;
#[cfg(test)]
pub(crate) mod tests;

use std::fmt;

use serde::Deserialize;
use serde_json::Value;

use crate::error::{Error, ErrorKind};
use crate::images::decode_base64;

use crate::envelope::valid_signing_name;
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

/// Puts the marks and the watermark of `request` on `pdf`, which must be unsigned and have no
/// form fields.
pub fn stamp(
    pdf: &[u8],
    request: &StampRequest<'_>,
    limits: &Limits,
) -> Result<Vec<u8>, StampError> {
    stamp_with(pdf, request, limits, MAX_STAMP_IMAGES, limits.maximum_pixels)
}

/// [`stamp`] with its own cap on the number of images and on the pixels they may hold together,
/// for callers that paint more than 32.
pub(crate) fn stamp_with(
    pdf: &[u8],
    request: &StampRequest<'_>,
    limits: &Limits,
    max_images: usize,
    image_pixels: u64,
) -> Result<Vec<u8>, StampError> {
    let source = source::load(pdf, limits)?;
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
        };
        if !inside || !content_fits {
            return Err(StampError::InvalidMark);
        }
    }
    Ok(())
}

impl From<StampError> for Error {
    fn from(error: StampError) -> Error {
        let (kind, code) = match error {
            StampError::SignedPdf => (ErrorKind::Document, Some("pdf_already_signed")),
            StampError::FormFields => (ErrorKind::Document, Some("pdf_has_form_fields")),
            StampError::InvalidRequest => (ErrorKind::Request, None),
            StampError::LimitExceeded => (ErrorKind::Limit, None),
            StampError::InvalidPdf
            | StampError::UnsupportedPage
            | StampError::InvalidMark
            | StampError::InvalidWatermark
            | StampError::InvalidImage
            | StampError::WriteFailed => (ErrorKind::Document, None),
        };

        Error { kind, message: error.to_string(), code }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MarkBody {
    page: usize,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    image: Option<usize>,
    text: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WatermarkBody {
    label: String,
}

/// Runs a `/v1/stamp` request: `pdf`, and optionally `images`, `marks` and `watermark`.
pub(crate) fn run_job(
    fields: &serde_json::Map<String, Value>,
    limits: &Limits,
) -> Result<Vec<u8>, Error> {
    let malformed = |what: &str| Error::request(format!("Invalid {what} in the stamp request"));
    let pdf = decode_base64(fields.get("pdf")).map_err(Error::request)?;

    let encoded: Vec<Value> = match fields.get("images") {
        None => Vec::new(),
        Some(value) => Vec::<Value>::deserialize(value).map_err(|_| malformed("images"))?,
    };
    if encoded.len() > MAX_STAMP_IMAGES {
        return Err(StampError::LimitExceeded.into());
    }
    let images = encoded
        .iter()
        .map(|value| decode_base64(Some(value)).map_err(Error::request))
        .collect::<Result<Vec<_>, _>>()?;
    let image_refs: Vec<&[u8]> = images.iter().map(Vec::as_slice).collect();

    let bodies: Vec<MarkBody> = match fields.get("marks") {
        None => Vec::new(),
        Some(value) => Vec::<MarkBody>::deserialize(value).map_err(|_| malformed("marks"))?,
    };
    let marks = bodies
        .into_iter()
        .map(|body| {
            let content = match (body.image, body.text) {
                (Some(index), None) => StampContent::Image(index),
                (None, Some(text)) => StampContent::Text(text),
                _ => return Err(Error::request("A mark needs exactly one of image and text")),
            };

            Ok(StampMark {
                page: body.page,
                x: body.x,
                y: body.y,
                width: body.width,
                height: body.height,
                content,
            })
        })
        .collect::<Result<Vec<_>, Error>>()?;

    let watermark = match fields.get("watermark") {
        None => None,
        Some(value) => {
            Some(WatermarkBody::deserialize(value).map_err(|_| malformed("watermark"))?.label)
        }
    };

    let request =
        StampRequest { images: &image_refs, marks: &marks, watermark: watermark.as_deref() };

    Ok(stamp(&pdf, &request, limits)?)
}
