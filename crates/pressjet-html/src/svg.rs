//! Turn a self-contained inline SVG into an image for the native layout.
use base64::{Engine, engine::general_purpose::STANDARD};
use resvg::{tiny_skia, usvg};

pub(crate) fn rasterize(
    markup: &str,
    remaining: &mut u32,
) -> Result<(String, f32, f32), &'static str> {
    let options = usvg::Options {
        image_href_resolver: usvg::ImageHrefResolver {
            resolve_data: Box::new(|_, _, _| None),
            resolve_string: Box::new(|_, _| None),
        },
        ..Default::default()
    };
    let tree = usvg::Tree::from_str(markup, &options).map_err(|_| "Invalid inline SVG")?;
    let (width, height) = (tree.size().width(), tree.size().height());
    // The PDF scales this image to its layout box. Use at most 2× its original resolution.
    let scale = (2048.0 / width.max(height)).min(2.0);
    let columns = (width * scale).ceil().max(1.0) as u32;
    let rows = (height * scale).ceil().max(1.0) as u32;
    *remaining = remaining
        .checked_sub(columns * rows)
        .ok_or("Inline SVGs exceed the document image size limit")?;
    let mut pixmap =
        tiny_skia::Pixmap::new(columns, rows).ok_or("Inline SVG exceeds the image size limit")?;
    resvg::render(&tree, tiny_skia::Transform::from_scale(scale, scale), &mut pixmap.as_mut());
    let png = pixmap.encode_png().map_err(|_| "Could not encode the inline SVG")?;
    Ok((STANDARD.encode(png), width * 0.75, height * 0.75))
}
