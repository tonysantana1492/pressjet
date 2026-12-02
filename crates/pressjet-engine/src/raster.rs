//! Rasterization: PDF pages to PNG with hayro, and single images normalized to PNG.

use std::io::Cursor;
use std::sync::Arc;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::Pdf;
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{PixmapSettings, RenderCache, RenderSettings, render};
use image::imageops::FilterType;
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader};
use serde_json::Value;

use crate::limits::Limits;

const DEFAULT_SCALE: f64 = 1.25;
const MAXIMUM_SCALE: f64 = 4.0;
const DEFAULT_IMAGE_DIMENSION: f64 = 1600.0;
const MAXIMUM_IMAGE_DIMENSION: f64 = 4096.0;
const PDF_MIME_TYPE: &str = "application/pdf";
const IMAGE_MIME_TYPES: [&str; 3] = ["image/png", "image/jpeg", "image/webp"];
const PDF_MAGIC: &[u8] = b"%PDF-";

pub struct PageImage {
    pub page_number: usize,
    pub width: u32,
    pub height: u32,
    pub png: Vec<u8>,
}

/// The pages of a preview, written as the JSON document the client reads.
pub struct Preview {
    pub total_pages: usize,
    pub pages: Vec<PageImage>,
}

impl Preview {
    /// Serializes the preview; `pdf_base64` adds the document itself, as the preview operation does.
    pub fn finish(self, pdf_base64: Option<&str>) -> Vec<u8> {
        let capacity = self.pages.iter().map(|page| page.png.len() * 4 / 3 + 128).sum::<usize>()
            + pdf_base64.map_or(0, str::len)
            + 64;

        let mut json = String::with_capacity(capacity);

        json.push_str(&format!("{{\"totalPages\":{},\"pages\":[", self.total_pages));

        for (index, page) in self.pages.iter().enumerate() {
            if index > 0 {
                json.push(',');
            }

            json.push_str(&format!(
                "{{\"pageNumber\":{},\"width\":{},\"height\":{},\"dataUrl\":\"data:image/png;base64,",
                page.page_number, page.width, page.height
            ));
            STANDARD.encode_string(&page.png, &mut json);
            json.push_str("\"}");
        }

        json.push(']');

        if let Some(pdf) = pdf_base64 {
            json.push_str(",\"pdfBase64\":\"");
            json.push_str(pdf);
            json.push('"');
        }

        json.push('}');

        json.into_bytes()
    }
}

/// An option that must be a positive number up to `maximum`, or absent.
fn positive(value: Option<&Value>, fallback: f64, maximum: f64) -> Result<f64, String> {
    match value {
        None => Ok(fallback),
        Some(value) => value
            .as_f64()
            .filter(|number| number.is_finite() && *number > 0.0 && *number <= maximum)
            .ok_or_else(|| "Invalid rasterization limit".to_string()),
    }
}

pub fn rasterize(
    bytes: &[u8],
    options: Option<&Value>,
    limits: &Limits,
) -> Result<Preview, String> {
    let options = options.and_then(Value::as_object).ok_or("Invalid rasterization options")?;
    let page_limit = limits.maximum_pages as f64;
    let pixel_limit = limits.maximum_pixels as f64;
    let maximum_pages = positive(options.get("maximumPages"), page_limit, page_limit)?;
    let maximum_pixels = positive(options.get("maximumInputPixels"), pixel_limit, pixel_limit)?;
    let scale = positive(options.get("scale"), DEFAULT_SCALE, MAXIMUM_SCALE)?;

    let mime_type = match options.get("mimeType") {
        None | Some(Value::Null) => PDF_MIME_TYPE,
        Some(Value::String(mime_type)) => mime_type.as_str(),
        Some(_) => return Err("Unsupported preview format".into()),
    };

    if maximum_pages.fract() != 0.0 {
        return Err("Invalid page selection".into());
    }

    if mime_type != PDF_MIME_TYPE {
        if !IMAGE_MIME_TYPES.contains(&mime_type) {
            return Err("Unsupported preview format".into());
        }

        let dimension = positive(
            options.get("maximumImageDimension"),
            DEFAULT_IMAGE_DIMENSION,
            MAXIMUM_IMAGE_DIMENSION,
        )?;

        return rasterize_image(bytes, dimension, maximum_pixels);
    }

    rasterize_pdf(bytes, 1, maximum_pages as usize, maximum_pixels, scale as f32, usize::MAX)
}

/// Turns the image upright, fits it inside the square without enlarging it, and encodes PNG.
fn rasterize_image(
    bytes: &[u8],
    maximum_dimension: f64,
    maximum_pixels: f64,
) -> Result<Preview, String> {
    let unreadable = || "Unreadable image".to_string();
    let reader =
        ImageReader::new(Cursor::new(bytes)).with_guessed_format().map_err(|_| unreadable())?;
    let mut decoder = reader.into_decoder().map_err(|_| unreadable())?;
    let (width, height) = decoder.dimensions();

    if f64::from(width) * f64::from(height) > maximum_pixels {
        return Err("Image pixel budget exceeded".into());
    }

    let orientation = decoder.orientation().map_err(|_| unreadable())?;
    let mut image = DynamicImage::from_decoder(decoder).map_err(|_| unreadable())?;

    image.apply_orientation(orientation);

    let (width, height) = (f64::from(image.width()), f64::from(image.height()));
    let ratio = (maximum_dimension / width).min(maximum_dimension / height);

    if ratio < 1.0 {
        let fitted = |side: f64| ((side * ratio).round() as u32).max(1);

        image = image.resize_exact(fitted(width), fitted(height), FilterType::Lanczos3);
    }

    let mut png = Vec::new();

    image.write_to(&mut Cursor::new(&mut png), ImageFormat::Png).map_err(|_| unreadable())?;

    Ok(Preview {
        total_pages: 1,
        pages: vec![PageImage {
            page_number: 1,
            width: image.width(),
            height: image.height(),
            png,
        }],
    })
}

/// Renders a one-based contiguous range directly to PNG bytes for local file consumers.
pub fn preview_pdf_pages(
    bytes: &[u8],
    first: usize,
    count: usize,
    scale: f64,
    limits: &Limits,
) -> Result<Preview, String> {
    if first == 0
        || count == 0
        || count > limits.maximum_pages
        || !(scale > 0.0 && scale <= MAXIMUM_SCALE)
    {
        return Err("Invalid preview range or scale".into());
    }
    rasterize_pdf(
        bytes,
        first,
        count,
        limits.maximum_pixels as f64,
        scale as f32,
        limits.maximum_response_bytes,
    )
}

fn rasterize_pdf(
    bytes: &[u8],
    first: usize,
    maximum_pages: usize,
    maximum_pixels: f64,
    scale: f32,
    mut remaining_bytes: usize,
) -> Result<Preview, String> {
    if !bytes.starts_with(PDF_MAGIC) {
        return Err("Invalid PDF".into());
    }

    let pdf = Pdf::new(Arc::new(bytes.to_vec())).map_err(|_| "Invalid PDF")?;
    let pages = pdf.pages();
    let total_pages = pages.len();
    let start = first - 1;
    let count = total_pages.saturating_sub(start).min(maximum_pages);

    if count == 0 {
        return Err(if total_pages == 0 { "Empty PDF" } else { "Page outside PDF" }.into());
    }

    let oversized = pages.iter().skip(start).take(count).any(|page| {
        let (width, height) = page.render_dimensions();

        f64::from(width) * f64::from(height) * f64::from(scale).powi(2) > maximum_pixels
    });

    if oversized {
        return Err("PDF pixel budget exceeded".into());
    }

    let cache = RenderCache::new();
    let interpreter = InterpreterSettings::default();
    let settings = RenderSettings::default();
    let pixmap_settings = PixmapSettings { x_scale: scale, y_scale: scale, bg_color: WHITE };
    let mut images = Vec::with_capacity(count);

    for (index, page) in pages.iter().skip(start).take(count).enumerate() {
        let pixmap = render(page, &cache, &interpreter, &settings, &pixmap_settings);
        let (width, height) = (u32::from(pixmap.width()), u32::from(pixmap.height()));
        let png = pixmap.into_png().map_err(|_| "PDF page has no image")?;

        remaining_bytes =
            remaining_bytes.checked_sub(png.len()).ok_or("Preview byte budget exceeded")?;
        images.push(PageImage { page_number: first + index, width, height, png });
    }

    Ok(Preview { total_pages, pages: images })
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use image::{ImageFormat, RgbImage};
    use serde_json::{Value, json};

    use super::rasterize;
    use crate::flow::draw_flow;
    use crate::limits::Limits;

    const LIMITS: Limits = Limits {
        maximum_pages: 8,
        maximum_pixels: 2_000_000,
        maximum_nodes: 1_000,
        maximum_response_bytes: 1 << 24,
        maximum_redaction_millis: 30_000,
    };

    fn two_pages() -> Vec<u8> {
        let flow = json!({
            "page": { "width": 200, "height": 300, "margin": 20 },
            "defaults": { "size": 12, "gap": 18 },
            "commands": [{ "type": "text", "text": "First page" }, { "type": "page" }, { "type": "text", "text": "Second page" }],
        });

        draw_flow(Some(&flow), None, &LIMITS).expect("a drawn PDF")
    }

    fn preview(bytes: &[u8], options: Value) -> Result<Value, String> {
        rasterize(bytes, Some(&options), &LIMITS)
            .map(|preview| serde_json::from_slice(&preview.finish(None)).expect("valid JSON"))
    }

    #[test]
    fn renders_only_the_requested_pages_at_the_requested_scale() {
        let result =
            preview(&two_pages(), json!({ "scale": 2, "maximumPages": 1 })).expect("a preview");
        let pages = result["pages"].as_array().expect("pages");

        assert_eq!((result["totalPages"].as_u64(), pages.len()), (Some(2), 1));
        assert_eq!(
            (
                pages[0]["pageNumber"].as_u64(),
                pages[0]["width"].as_u64(),
                pages[0]["height"].as_u64()
            ),
            (Some(1), Some(400), Some(600))
        );

        let data = pages[0]["dataUrl"]
            .as_str()
            .and_then(|url| url.strip_prefix("data:image/png;base64,"))
            .expect("a PNG data URL");
        let png = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, data)
            .expect("base64");
        let image =
            image::load_from_memory_with_format(&png, ImageFormat::Png).expect("a PNG").to_rgb8();

        assert_eq!(image.dimensions(), (400, 600));
        // White paper with some ink on it.
        assert_eq!(image.get_pixel(399, 599).0, [255, 255, 255]);
        assert!(image.pixels().any(|pixel| pixel.0[0] < 128));
    }

    #[test]
    fn refuses_options_outside_their_bounds() {
        let pdf = two_pages();

        assert!(preview(&pdf, json!({ "scale": 2, "maximumInputPixels": 100 })).is_err());
        assert!(preview(&pdf, json!({ "scale": 5 })).is_err());
        assert!(preview(&pdf, json!({ "maximumPages": 1.5 })).is_err());
        assert!(preview(&pdf, json!({ "maximumPages": 9 })).is_err());
        assert!(preview(&pdf, json!({ "mimeType": "text/html" })).is_err());
        assert!(preview(b"not a PDF", json!({})).is_err());
        assert!(rasterize(&pdf, None, &LIMITS).is_err());
    }

    #[test]
    fn fits_an_image_inside_the_square_without_enlarging_it() {
        let mut png = Vec::new();

        RgbImage::from_pixel(300, 100, image::Rgb([10, 200, 90]))
            .write_to(&mut Cursor::new(&mut png), ImageFormat::Png)
            .expect("a PNG");

        let fitted =
            preview(&png, json!({ "mimeType": "image/png", "maximumImageDimension": 150 }))
                .expect("a preview");
        let untouched = preview(&png, json!({ "mimeType": "image/jpeg" })).expect("a preview");

        assert_eq!(
            (fitted["pages"][0]["width"].as_u64(), fitted["pages"][0]["height"].as_u64()),
            (Some(150), Some(50))
        );
        assert_eq!(
            (untouched["pages"][0]["width"].as_u64(), untouched["totalPages"].as_u64()),
            (Some(300), Some(1))
        );
        assert!(
            preview(&png, json!({ "mimeType": "image/png", "maximumInputPixels": 1000 })).is_err()
        );
    }
}
