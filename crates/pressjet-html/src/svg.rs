//! Turn a self-contained inline SVG into an image for the native layout, or, when it has text,
//! into the markup of a native `svg` node.
use crate::hash::{HashMap, HashMapExt};

use base64::{Engine, engine::general_purpose::STANDARD};
use resvg::{tiny_skia, usvg};

use crate::dom::{Element, Svg};

/// The pixels a document's inline SVGs may be drawn with, all distinct images together.
pub(crate) const PIXELS: u32 = 8_000_000;

/// The bytes of PNG text and SVG markup a document's inline SVG placements may copy into the
/// tree, all placements together. A raster's base64 PNG is at most 4/3 of 4 bytes per pixel, one
/// per row and a fixed header: about 5.3 bytes per pixel, so charging every placement its pixels
/// against [`PIXELS`] let a document place about 43 MB of PNG text. 8 bytes per pixel is about 1.5
/// times that, so any document that placed its SVGs within that pixel charge still places them.
pub(crate) const PLACED_BYTES: usize = 8 * PIXELS as usize;

/// A rasterised SVG: its PNG in base64, and its width and height in points.
type Raster = (String, f32, f32);

/// A document's inline SVGs, each rasterised once however often it is placed.
///
/// The raster depends on the markup alone: [`rasterize`] reads nothing else (fixed options, no
/// fonts, no external resources, no inherited style), so equal markup gives an equal image and
/// the markup is the key. Rasterising charges [`PIXELS`] once per distinct image; every placement
/// copies the PNG text into the tree and charges [`PLACED_BYTES`] for that copy.
pub(crate) struct Rasters<'a> {
    /// The placements still to come of each markup that occurs more than once, and its raster
    /// once drawn; the last placement takes the raster instead of copying it. Every occurrence
    /// in the elements is counted, so a raster whose later placements never happen (an
    /// occurrence the build skips, such as one under `display: none`) is kept until the
    /// compile ends.
    repeated: HashMap<&'a str, (usize, Option<Raster>)>,
    pixels_remaining: u32,
    placed_bytes_remaining: usize,
}

impl<'a> Rasters<'a> {
    pub fn new(elements: &'a [Element]) -> Self {
        let mut repeated: HashMap<&'a str, (usize, Option<Raster>)> = HashMap::new();

        for element in elements {
            if let Some(Ok(Svg::Raster(markup))) = &element.svg {
                repeated.entry(markup.as_str()).or_default().0 += 1;
            }
        }
        repeated.retain(|_, (placements, _)| *placements > 1);

        Rasters { repeated, pixels_remaining: PIXELS, placed_bytes_remaining: PLACED_BYTES }
    }

    /// The image for one placement of `markup`.
    pub fn place(&mut self, markup: &'a str) -> Result<Raster, &'static str> {
        let Some((placements, cached)) = self.repeated.get_mut(markup) else {
            let raster = rasterize(markup, &mut self.pixels_remaining)?;
            charge(&mut self.placed_bytes_remaining, &raster)?;
            return Ok(raster);
        };
        // A placement beyond those counted finds no raster and draws the image again, charged again.
        let raster = match cached.take() {
            Some(raster) => raster,
            None => rasterize(markup, &mut self.pixels_remaining)?,
        };

        *placements = placements.saturating_sub(1);
        // The last placement takes the raster; the others copy it once their copy is charged.
        if *placements == 0 {
            charge(&mut self.placed_bytes_remaining, &raster)?;
            return Ok(raster);
        }
        let placed = charge(&mut self.placed_bytes_remaining, &raster).map(|()| raster.clone());
        *cached = Some(raster);
        placed
    }

    /// The markup and size for one placement of an SVG drawn by a native `svg` node. Every
    /// placement copies the markup into the tree and is charged for it.
    pub fn native(&mut self, markup: &str) -> Result<(String, f32, f32), &'static str> {
        let tree = parse(markup).map_err(|_| "Invalid inline SVG")?;
        let placed = (markup.to_owned(), tree.size().width() * 0.75, tree.size().height() * 0.75);

        charge(&mut self.placed_bytes_remaining, &placed)?;
        Ok(placed)
    }
}

/// Root viewport metadata for the replaced element. The SVG parser already
/// validates the artwork; the root's aspect-ratio alignment determines how its
/// viewport is placed in a differently shaped CSS box.
pub(crate) struct Viewport {
    pub relative: bool,
    pub fit: Option<&'static str>,
    pub position: &'static str,
}

pub(crate) fn viewport(markup: &str) -> Option<Viewport> {
    let document = usvg::roxmltree::Document::parse(markup).ok()?;
    let root = document.root_element();
    root.attribute("viewBox")?;
    let relative = ["width", "height"]
        .into_iter()
        .all(|key| root.attribute(key).is_none_or(|value| value.ends_with('%') || value == "auto"));
    let mut tokens =
        root.attribute("preserveAspectRatio").unwrap_or("xMidYMid meet").split_ascii_whitespace();
    let first = tokens.next().unwrap_or("xMidYMid");
    let align = if first == "defer" { tokens.next().unwrap_or("xMidYMid") } else { first };
    let position = match align {
        "xMinYMin" => "left top",
        "xMidYMin" => "center top",
        "xMaxYMin" => "right top",
        "xMinYMid" => "left center",
        "xMaxYMid" => "right center",
        "xMinYMax" => "left bottom",
        "xMidYMax" => "center bottom",
        "xMaxYMax" => "right bottom",
        _ => "center center",
    };
    let fit = if align == "none" {
        None
    } else if tokens.next() == Some("slice") {
        Some("cover")
    } else {
        Some("contain")
    };
    Some(Viewport { relative, fit, position })
}

/// Reads the markup of both drawings.
fn parse(markup: &str) -> Result<usvg::Tree, usvg::Error> {
    usvg::Tree::from_str(markup, &usvg::Options::default(), &resolvers())
}

/// Nothing outside the markup is ever loaded.
fn resolvers() -> usvg::Resolvers<'static> {
    usvg::Resolvers {
        image_href: usvg::ImageHrefResolver {
            resolve_data: Box::new(|_, _, _, _| None),
            resolve_string: Box::new(|_, _, _| None),
        },
    }
}

fn charge(remaining: &mut usize, (png, _, _): &Raster) -> Result<(), &'static str> {
    *remaining = remaining
        .checked_sub(png.len())
        .ok_or("Inline SVGs exceed the document image size limit")?;
    Ok(())
}

#[cfg(test)]
thread_local! {
    static RASTERISED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The inline SVGs rasterised on this thread since the last call.
#[cfg(test)]
pub(crate) fn take_rasterised() -> usize {
    RASTERISED.with(|counted| counted.replace(0))
}

fn rasterize(markup: &str, remaining: &mut u32) -> Result<(String, f32, f32), &'static str> {
    #[cfg(test)]
    RASTERISED.with(|counted| counted.set(counted.get() + 1));
    let tree = parse(markup).map_err(|_| "Invalid inline SVG")?;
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

/// Use the inline SVG parser and its local-reference checks for image attachments.
pub(crate) fn attach(elements: &mut [Element], images: &HashMap<&str, &str>) {
    let mut remaining = PLACED_BYTES;
    for el in elements.iter_mut().filter(|el| el.name == "img") {
        let Some(source) = el.attribute("src") else { continue };
        let Some(data) =
            source.split_once(";base64,").map(|(_, s)| s).or_else(|| images.get(source).copied())
        else {
            continue;
        };
        if data.len() > 180_000
            || !matches!(data.as_bytes().first(), Some(b'P' | b'I' | b'C' | b'D' | b'7'))
        {
            continue;
        }
        let Ok(bytes) = STANDARD.decode(data) else { continue };
        let Ok(text) = std::str::from_utf8(&bytes) else { continue };
        let text = text.trim_start_matches('\u{feff}').trim_start();
        if !text.starts_with('<') || !text.contains("<svg") {
            continue;
        }
        let Some(left) = remaining.checked_sub(text.len()) else {
            el.svg = Some(Err("SVG attachments exceed the document limit"));
            continue;
        };
        remaining = left;
        el.svg = Some(
            crate::dom::parse(text, 8192, false)
                .ok()
                .and_then(|(elements, _)| elements.into_iter().find_map(|e| e.svg))
                .unwrap_or(Err("Invalid SVG attachment")),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::Rasters;

    #[test]
    fn native_placements_are_sized_and_charged_for_the_markup_they_copy() {
        let markup =
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="4"><text>A</text></svg>"#;
        let mut rasters = Rasters::new(&[]);

        rasters.placed_bytes_remaining = 2 * markup.len();
        assert_eq!(rasters.native(markup), Ok((markup.to_owned(), 6.0, 3.0)));
        assert!(rasters.native(markup).is_ok());
        assert_eq!(rasters.native(markup), Err("Inline SVGs exceed the document image size limit"));
        assert_eq!(rasters.native("<svg"), Err("Invalid inline SVG"));
    }
}
