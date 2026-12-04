//! Embedded images: PNG and JPEG only, measured before they are decoded, within a pixel budget.

use std::collections::HashMap;
use std::io::Cursor;
use std::sync::Arc;

use base64::Engine;
use base64::alphabet::STANDARD;
use base64::engine::DecodePaddingMode;
use base64::engine::general_purpose::{GeneralPurpose, GeneralPurposeConfig};
use image::metadata::Orientation;
use image::{ImageDecoder, ImageFormat, ImageReader};
use krilla::geom::{Size, Transform};
use krilla::image::Image;
use serde_json::Value;

/// Immutable compressed images supplied separately from a native layout.
pub type ImageAssets = HashMap<String, Arc<Vec<u8>>>;

/// Accepts what Node's base64 decoder accepts once the text has passed the strict shape check.
const LENIENT: GeneralPurpose = GeneralPurpose::new(
    &STANDARD,
    GeneralPurposeConfig::new()
        .with_decode_padding_mode(DecodePaddingMode::Indifferent)
        .with_decode_allow_trailing_bits(true),
);

/// The base64 part of a `data:<type>;base64,` URL, or the text itself when it is not one.
fn strip_data_url(text: &str) -> &str {
    let Some(rest) = text.strip_prefix("data:") else { return text };

    match rest.split_once(',') {
        Some((header, data)) if header.ends_with(";base64") && header.len() <= 128 => data,
        _ => text,
    }
}

/// Strict base64 text, optionally inside a `data:` URL: the standard alphabet, at most two padding
/// characters, a multiple of four in length, and at least one decoded byte.
pub fn decode_base64(value: Option<&Value>) -> Result<Vec<u8>, String> {
    let invalid = || "Invalid binary content".to_string();
    let text = value.and_then(Value::as_str).ok_or_else(invalid)?;
    let text = strip_data_url(text);
    let data = text.trim_end_matches('=');
    let padding = text.len() - data.len();

    let well_formed = !data.is_empty()
        && padding <= 2
        && text.len().is_multiple_of(4)
        && data.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'+' || byte == b'/');

    if !well_formed {
        return Err(invalid());
    }

    let decoded = LENIENT.decode(data).map_err(|_| invalid())?;

    if decoded.is_empty() {
        return Err("Empty binary content".into());
    }

    Ok(decoded)
}

pub struct Picture {
    pub image: Image,
    /// The size as a viewer sees it, after the camera's orientation is applied.
    pub width: f32,
    pub height: f32,
    orientation: Orientation,
    pixels: u64,
}

impl Picture {
    /// How to draw the stored pixels so the upright picture fills the box at `(x, y)`: the
    /// transform to push and the size to draw. A photo taken with the camera turned is stored
    /// sideways with a note of its orientation; the note is honoured here, without re-encoding.
    pub fn placement(&self, x: f32, y: f32, width: f32, height: f32) -> Option<(Transform, Size)> {
        let (right, bottom) = (x + width, y + height);

        // Each row is the matrix that carries a stored pixel to its upright place.
        let (matrix, turned) = match self.orientation {
            Orientation::NoTransforms => ([1.0, 0.0, 0.0, 1.0, x, y], false),
            Orientation::Rotate90 => ([0.0, 1.0, -1.0, 0.0, right, y], true),
            Orientation::Rotate180 => ([-1.0, 0.0, 0.0, -1.0, right, bottom], false),
            Orientation::Rotate270 => ([0.0, -1.0, 1.0, 0.0, x, bottom], true),
            Orientation::FlipHorizontal => ([-1.0, 0.0, 0.0, 1.0, right, y], false),
            Orientation::FlipVertical => ([1.0, 0.0, 0.0, -1.0, x, bottom], false),
            Orientation::Rotate90FlipH => ([0.0, 1.0, 1.0, 0.0, x, y], true),
            Orientation::Rotate270FlipH => ([0.0, -1.0, -1.0, 0.0, right, bottom], true),
        };

        let [sx, ky, kx, sy, tx, ty] = matrix;
        let size = if turned { Size::from_wh(height, width) } else { Size::from_wh(width, height) };

        Some((Transform::from_row(sx, ky, kx, sy, tx, ty), size?))
    }
}

/// Counts the pixels of every image a document embeds against one budget.
pub struct PixelBudget {
    used: u64,
    maximum: u64,
    interpolate: bool,
}

impl PixelBudget {
    pub fn new(maximum: u64) -> Self {
        PixelBudget { used: 0, maximum, interpolate: true }
    }

    pub(crate) fn disable_interpolation(&mut self) {
        self.interpolate = false;
    }

    /// Reads the format and size from the header, charges the budget, and prepares the image for
    /// embedding. The pixels themselves are decoded only when the PDF is written.
    pub fn admit(&mut self, bytes: Vec<u8>) -> Result<Arc<Picture>, String> {
        self.admit_shared(Arc::new(bytes))
    }

    pub fn admit_shared(&mut self, bytes: Arc<Vec<u8>>) -> Result<Arc<Picture>, String> {
        crate::inspect::span(crate::inspect::Phase::Images, || self.admit_untimed(bytes))
    }

    fn admit_untimed(&mut self, bytes: Arc<Vec<u8>>) -> Result<Arc<Picture>, String> {
        let unreadable = || "Unreadable image".to_string();
        let reader = ImageReader::new(Cursor::new(bytes.as_slice()))
            .with_guessed_format()
            .map_err(|_| unreadable())?;
        let format = match reader.format() {
            Some(format @ (ImageFormat::Png | ImageFormat::Jpeg)) => format,
            Some(_) => return Err("Embedded images must be PNG or JPEG".into()),
            None => return Err(unreadable()),
        };
        let mut decoder = reader.into_decoder().map_err(|_| unreadable())?;
        let (stored_width, stored_height) = decoder.dimensions();

        // Only JPEG carries a camera orientation that viewers honour.
        let orientation = match format {
            ImageFormat::Jpeg => decoder.orientation().unwrap_or(Orientation::NoTransforms),
            _ => Orientation::NoTransforms,
        };

        drop(decoder);

        let pixels = u64::from(stored_width) * u64::from(stored_height);
        self.charge(pixels)?;

        let data: Arc<dyn AsRef<[u8]> + Send + Sync> = bytes;

        let image = match format {
            ImageFormat::Png => Image::from_png(data.into(), self.interpolate),
            ImageFormat::Jpeg => Image::from_jpeg(data.into(), self.interpolate),
            _ => return Err("Embedded images must be PNG or JPEG".into()),
        }
        .map_err(|_| unreadable())?;

        let turned = matches!(
            orientation,
            Orientation::Rotate90
                | Orientation::Rotate270
                | Orientation::Rotate90FlipH
                | Orientation::Rotate270FlipH
        );

        let (stored_width, stored_height) = image.size();
        let (width, height) =
            if turned { (stored_height, stored_width) } else { (stored_width, stored_height) };

        Ok(Arc::new(Picture {
            image,
            width: width as f32,
            height: height as f32,
            orientation,
            pixels,
        }))
    }

    pub(crate) fn count_again(&mut self, picture: &Picture) -> Result<(), String> {
        self.charge(picture.pixels)
    }

    fn charge(&mut self, pixels: u64) -> Result<(), String> {
        self.used = self
            .used
            .checked_add(pixels)
            .filter(|used| *used <= self.maximum)
            .ok_or("Image pixel budget exceeded")?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::decode_base64;
    use base64::Engine;

    #[test]
    fn unsupported_image_types_are_refused_before_decoder_setup() {
        let bytes = b"RIFF0000WEBP".to_vec();
        assert_eq!(
            super::PixelBudget::new(100).admit(bytes).err().as_deref(),
            Some("Embedded images must be PNG or JPEG")
        );
    }

    #[test]
    fn all_padding_lengths_round_trip_with_and_without_a_data_url() {
        for length in 1..=256 {
            let bytes: Vec<u8> = (0..length).map(|i| (i * 73) as u8).collect();
            let text = base64::engine::general_purpose::STANDARD.encode(&bytes);
            for prefix in ["", "data:application/pdf;base64,"] {
                assert_eq!(decode_base64(Some(&json!(format!("{prefix}{text}")))).unwrap(), bytes);
                assert!(decode_base64(Some(&json!(format!("{prefix}{text}#")))).is_err());
            }
        }
    }

    #[test]
    fn reads_plain_base64_and_data_urls_only() {
        assert_eq!(decode_base64(Some(&json!("aGk="))).expect("bytes"), b"hi");
        assert_eq!(
            decode_base64(Some(&json!("data:image/png;base64,aGk="))).expect("bytes"),
            b"hi"
        );
        assert!(decode_base64(Some(&json!("data:image/png,aGk="))).is_err());
        assert!(decode_base64(Some(&json!("https://example.com/a.png"))).is_err());
        assert!(decode_base64(Some(&json!(""))).is_err());
    }
}
