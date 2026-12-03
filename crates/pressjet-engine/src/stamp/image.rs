//! Stamp images: PNGs checked against the limits and written as image XObjects.

use std::io::Cursor;

use image::{ImageFormat, ImageReader, RgbaImage};
use lopdf::{Document, ObjectId, Stream, dictionary};

use super::{MAX_STAMP_IMAGE_BYTES, MAX_STAMP_IMAGE_PIXELS, StampError};

/// An image written into the document, with its size in pixels.
pub(super) struct Embedded {
    pub id: ObjectId,
    pub width: u32,
    pub height: u32,
}

/// Decodes `png` after checking its size and taking its pixels from `pixels_left`.
pub(super) fn decode(png: &[u8], pixels_left: &mut u64) -> Result<RgbaImage, StampError> {
    if png.len() > MAX_STAMP_IMAGE_BYTES {
        return Err(StampError::InvalidImage);
    }
    let reader = || ImageReader::with_format(Cursor::new(png), ImageFormat::Png);
    let (width, height) = reader().into_dimensions().map_err(|_| StampError::InvalidImage)?;
    let pixels = u64::from(width) * u64::from(height);
    if pixels == 0 || pixels > MAX_STAMP_IMAGE_PIXELS {
        return Err(StampError::InvalidImage);
    }
    *pixels_left = pixels_left.checked_sub(pixels).ok_or(StampError::LimitExceeded)?;
    let image = reader().decode().map_err(|_| StampError::InvalidImage)?;
    if (image.width(), image.height()) != (width, height) {
        return Err(StampError::InvalidImage);
    }
    Ok(image.into_rgba8())
}

/// Checks that `png` is a PNG within the byte and pixel limits and decodes completely, without
/// keeping the pixels. A single image gets the whole pixel allowance.
pub(crate) fn check_png(png: &[u8]) -> Result<(), StampError> {
    let mut allowance = MAX_STAMP_IMAGE_PIXELS;
    decode(png, &mut allowance).map(drop)
}

/// One image XObject per input, with an SMask when any pixel is not opaque.
pub(super) fn embed(
    document: &mut Document,
    png: &[u8],
    pixels_left: &mut u64,
) -> Result<Embedded, StampError> {
    let image = decode(png, pixels_left)?;
    let (width, height) = image.dimensions();
    let pixels = image.as_raw().as_chunks::<4>().0;
    let rgb = pixels.iter().flat_map(|&[r, g, b, _]| [r, g, b]).collect();
    let mut xobject = picture(width, height, "DeviceRGB", rgb)?;
    if pixels.iter().any(|&[.., alpha]| alpha < u8::MAX) {
        let alpha = pixels.iter().map(|&[.., alpha]| alpha).collect();
        let mask = document.add_object(picture(width, height, "DeviceGray", alpha)?);
        xobject.dict.set("SMask", mask);
    }
    let id = document.add_object(xobject);
    Ok(Embedded { id, width, height })
}

/// An 8-bit image XObject, Flate-compressed.
fn picture(
    width: u32,
    height: u32,
    colour_space: &str,
    samples: Vec<u8>,
) -> Result<Stream, StampError> {
    let mut stream = Stream::new(
        dictionary! {
            "Type" => "XObject", "Subtype" => "Image",
            "Width" => i64::from(width), "Height" => i64::from(height),
            "ColorSpace" => colour_space, "BitsPerComponent" => 8,
        },
        samples,
    );
    stream.compress().map_err(|_| StampError::WriteFailed)?;
    Ok(stream)
}
