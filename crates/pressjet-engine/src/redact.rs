//! Flatten bounded documents to new page images with selected pixels removed.

use std::sync::Arc;

use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::Pdf;
use hayro::vello_cpu::{Pixels, color::palette::css::WHITE, peniko::ImageAlphaType};
use hayro::{PixmapSettings, RenderCache, RenderSettings, render};
use lopdf::content::{Content, Operation};
use lopdf::{Document, Object, Stream, dictionary};
use serde_json::Value;

use crate::limits::Limits;

const SCALE: f32 = 2.0;
const MAX_PAGES: usize = 20;
const MAX_RECTS: usize = 256;

#[derive(Debug)]
struct Region {
    page: usize,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

fn regions(value: &Value) -> Result<Vec<Region>, String> {
    let entries = value
        .as_array()
        .filter(|list| !list.is_empty() && list.len() <= MAX_RECTS)
        .ok_or("Send 1 to 256 redaction rectangles")?;
    entries
        .iter()
        .map(|entry| {
            let message = || "Each region needs page, x, y, width and height".to_owned();
            let fields =
                entry.as_object().filter(|fields| fields.len() == 5).ok_or_else(message)?;
            let point = |key: &str| {
                fields
                    .get(key)
                    .and_then(Value::as_f64)
                    .filter(|n| n.is_finite() && *n >= 0.0)
                    .ok_or_else(message)
            };
            let page = fields
                .get("page")
                .and_then(Value::as_u64)
                .filter(|page| (1..=MAX_PAGES as u64).contains(page))
                .ok_or_else(message)?;
            let region = Region {
                page: page as usize,
                x: point("x")?,
                y: point("y")?,
                width: point("width")?,
                height: point("height")?,
            };
            if region.width == 0.0 || region.height == 0.0 {
                return Err("Redaction rectangles must have positive dimensions".into());
            }
            Ok(region)
        })
        .collect()
}

pub(crate) fn signed(document: &Document) -> bool {
    document.objects.values().filter_map(|object| object.as_dict().ok()).any(|entry| {
        entry.has(b"ByteRange")
            || entry.get(b"Type").and_then(Object::as_name).is_ok_and(|n| n == b"Sig")
    })
}

/// Returns a fresh, image-only PDF. Rectangles use displayed top-left page coordinates in points.
pub fn redact_flattened(
    bytes: &[u8],
    rectangles: &Value,
    limits: &Limits,
) -> Result<Vec<u8>, String> {
    let regions = regions(rectangles)?;
    let input = crate::merge::load(bytes)?;
    if signed(&input) || input.catalog().ok().is_some_and(|catalog| catalog.has(b"Perms")) {
        return Err("Redaction requires an unsigned PDF".into());
    }
    let original_count = input.get_pages().len();
    drop(input);

    let source = Pdf::new(Arc::new(bytes.to_vec())).map_err(|_| "Invalid PDF")?;
    let pages = source.pages();
    if pages.is_empty()
        || pages.len() != original_count
        || pages.len() > limits.maximum_pages.min(MAX_PAGES)
    {
        return Err("PDF page count exceeds the supported range or cannot be read".into());
    }

    let mut pixels = limits.maximum_pixels.min(35_000_000);
    for (index, page) in pages.iter().enumerate() {
        let (width, height) = page.render_dimensions();
        if !(1.0..=2000.0).contains(&width) || !(1.0..=2000.0).contains(&height) {
            return Err("Redaction requires page sides between 1 and 2000 points".into());
        }
        let count = (width * SCALE).ceil() as u64 * (height * SCALE).ceil() as u64;
        pixels = pixels.checked_sub(count).ok_or("Redaction pixel budget exceeded")?;
        if regions.iter().filter(|area| area.page == index + 1).any(|area| {
            area.x + area.width > f64::from(width) || area.y + area.height > f64::from(height)
        }) {
            return Err("Redaction rectangle falls outside its page".into());
        }
    }
    if regions.iter().any(|area| area.page > pages.len()) {
        return Err("Redaction page is outside the PDF".into());
    }

    let cache = RenderCache::new();
    let interpreter = InterpreterSettings::default();
    let settings = RenderSettings::default();
    let pixmap = PixmapSettings { x_scale: SCALE, y_scale: SCALE, bg_color: WHITE };
    let mut output = Document::with_version("1.7");
    let parent = output.new_object_id();
    let mut children = Vec::new();
    let mut remaining = limits.maximum_response_bytes;
    for (index, page) in pages.iter().enumerate() {
        let (width, height) = page.render_dimensions();
        let pixmap = render(page, &cache, &interpreter, &settings, &pixmap);
        let (columns, rows) = (u32::from(pixmap.width()), u32::from(pixmap.height()));
        // Use the same straight-alpha conversion as PNG output, without encoding or decoding it.
        let rgb = match pixmap.try_take_rgb8(ImageAlphaType::Alpha) {
            Pixels::Rgb8(bytes) => bytes,
            Pixels::Rgba8(bytes) => {
                bytes.as_chunks::<4>().0.iter().flat_map(|&[r, g, b, _]| [r, g, b]).collect()
            }
        };
        let mut image =
            image::RgbImage::from_raw(columns, rows, rgb).ok_or("Unexpected raster dimensions")?;
        for area in regions.iter().filter(|area| area.page == index + 1) {
            let sx = f64::from(columns) / f64::from(width);
            let sy = f64::from(rows) / f64::from(height);
            let left = (area.x * sx).floor() as u32;
            let top = (area.y * sy).floor() as u32;
            let right = ((area.x + area.width) * sx).ceil() as u32;
            let bottom = ((area.y + area.height) * sy).ceil() as u32;
            for y in top..bottom.min(rows) {
                for x in left..right.min(columns) {
                    image.put_pixel(x, y, image::Rgb([0, 0, 0]));
                }
            }
        }
        let mut bitmap = Stream::new(
            dictionary! {
                "Type" => "XObject", "Subtype" => "Image",
                "Width" => i64::from(columns), "Height" => i64::from(rows),
                "ColorSpace" => "DeviceRGB", "BitsPerComponent" => 8
            },
            image.into_raw(),
        );
        bitmap.compress().map_err(|_| "Unable to encode the redacted page")?;
        remaining =
            remaining.checked_sub(bitmap.content.len()).ok_or("Redaction byte budget exceeded")?;
        let picture = output.add_object(bitmap);
        let operations = Content {
            operations: vec![
                Operation::new("q", vec![]),
                Operation::new(
                    "cm",
                    vec![width.into(), 0.into(), 0.into(), height.into(), 0.into(), 0.into()],
                ),
                Operation::new("Do", vec![Object::Name(b"PageImage".to_vec())]),
                Operation::new("Q", vec![]),
            ],
        }
        .encode()
        .map_err(|_| "Unable to encode the redacted page")?;
        let stream = output.add_object(Stream::new(dictionary! {}, operations));
        let id = output.add_object(dictionary! {
            "Type" => "Page", "Parent" => parent,
            "MediaBox" => vec![0.into(), 0.into(), width.into(), height.into()],
            "Contents" => stream,
            "Resources" => dictionary! { "XObject" => dictionary! { "PageImage" => picture } }
        });
        children.push(Object::Reference(id));
    }
    output.objects.insert(
        parent,
        Object::Dictionary(dictionary! {
            "Type" => "Pages", "Count" => children.len() as i64, "Kids" => children
        }),
    );
    let catalog = output.add_object(dictionary! { "Type" => "Catalog", "Pages" => parent });
    output.trailer.set("Root", catalog);
    let mut redacted = Vec::new();
    output.save_to(&mut redacted).map_err(|_| "Unable to write redacted PDF")?;
    if redacted.len() > limits.maximum_response_bytes {
        return Err("Redaction byte budget exceeded".into());
    }
    Ok(redacted)
}
