//! Embedded images: PNG, JPEG, GIF and WebP, measured before they are decoded, within a pixel budget.

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::hash::BuildHasher;
use std::io::Cursor;
use std::sync::{Arc, Mutex};

use base64::Engine;
use base64::alphabet::STANDARD;
use base64::engine::DecodePaddingMode;
use base64::engine::general_purpose::{GeneralPurpose, GeneralPurposeConfig};
use image::metadata::Orientation;
use image::{ImageDecoder, ImageFormat, ImageReader};
use krilla::geom::{Size, Transform};
use krilla::image::Image;
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::properties::field;

pub use crate::image_data::ImageData;

/// Immutable compressed images supplied separately from a native layout.
pub type ImageAssets = HashMap<String, ImageData>;

/// Accepts what Node's base64 decoder accepts once the text has passed the strict shape check.
pub(crate) const LENIENT: GeneralPurpose = GeneralPurpose::new(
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
    decode_base64_text(value.and_then(Value::as_str).ok_or("Invalid binary content")?)
}

fn decode_base64_text(text: &str) -> Result<Vec<u8>, String> {
    let invalid = || "Invalid binary content".to_string();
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

/// Inline sources shorter than this are left in the layout: holding their text costs less than
/// the reference that would replace it.
const INLINE_IMAGE_MINIMUM_TEXT: usize = 4 * 1024;

/// Decodes the base64 `src` of every image node in a layout handed over, one at a time, and
/// replaces each with a reference to the decoded bytes, so the text of an image is released as
/// soon as its bytes exist instead of when the whole tree is built. Identical images share one
/// copy. A source that does not decode is left as it was, so the tree reports it as before.
pub(crate) fn take_inline_images(root: &mut Value) -> ImageAssets {
    let mut assets = ImageAssets::new();
    let keys = std::hash::RandomState::new();
    let mut pending = vec![root];

    while let Some(value) = pending.pop() {
        match value {
            Value::Object(fields) => {
                if field(fields, "type").and_then(Value::as_str) == Some("image")
                    && let Some(source) = fields
                        .get_mut("properties")
                        .and_then(Value::as_object_mut)
                        .and_then(|properties| properties.get_mut("src"))
                    && source.as_str().is_some_and(|text| text.len() >= INLINE_IMAGE_MINIMUM_TEXT)
                    && let Ok(bytes) = decode_base64(Some(source))
                {
                    // A keyed hash with keys drawn for this request: a caller cannot craft two
                    // images that share a reference, and hashing costs far less than SHA-256.
                    let reference = format!(
                        "pressjet-inline-image:{}:{:016x}",
                        bytes.len(),
                        keys.hash_one(bytes.as_slice())
                    );

                    assets.entry(reference.clone()).or_insert_with(|| bytes.into());
                    // The text is dropped here, before the next image is decoded.
                    *source = Value::String(reference);
                }
                pending.extend(fields.values_mut());
            }
            Value::Array(items) => pending.extend(items.iter_mut()),
            _ => {}
        }
    }

    assets
}

/// Tells which of a document's images can be drawn, before it is built. All its images are decoded
/// under one pixel limit, the render's, and each file once.
pub struct ImageChecker<'a> {
    assets: Option<&'a ImageAssets>,
    state: RefCell<CheckedImages>,
}

struct CheckedImages {
    budget: PixelBudget,
    /// The answer for each file, by its digest.
    readable: HashMap<[u8; 32], bool>,
}

impl<'a> ImageChecker<'a> {
    pub fn new(assets: Option<&'a ImageAssets>, limits: &crate::Limits) -> Self {
        let budget = PixelBudget::new(limits.maximum_pixels);
        ImageChecker {
            assets,
            state: RefCell::new(CheckedImages { budget, readable: HashMap::new() }),
        }
    }

    /// Whether an image node with this `src`, base64 text or a reference in the assets, can be
    /// drawn. Past the pixel limit an image is not decoded and counts as readable: the render
    /// refuses a document over the limit by name.
    pub fn is_readable(&self, source: &str) -> bool {
        let data = match self.assets.and_then(|assets| assets.get(source)) {
            Some(data) => data.clone(),
            None => match decode_base64_text(source) {
                Ok(bytes) => bytes.into(),
                Err(_) => return false,
            },
        };
        let Ok(digest) = data.digest() else { return false };
        let CheckedImages { budget, readable } = &mut *self.state.borrow_mut();
        if let Some(readable) = readable.get(&digest) {
            return *readable;
        }

        let answer = match budget.admit_untimed(data.clone()) {
            Ok(_) => pixels_decode(&data),
            Err(reason) => reason.starts_with(PIXELS_EXCEEDED),
        };
        // Only the answer is kept: the prepared pictures would all stay in memory until the end.
        budget.pictures.clear();
        readable.insert(digest, answer);
        answer
    }
}

/// Whether the pixels of an image whose header was read decode too: krilla reports the ones that
/// do not only once the PDF is written. A JPEG's data goes into the PDF as it is.
fn pixels_decode(data: &ImageData) -> bool {
    if data.prefix(2).as_ref() == [0xFF, 0xD8] {
        return true;
    }

    let Ok(bytes) = data.bytes() else { return false };
    let decoder = ImageReader::new(Cursor::new(bytes.as_slice()))
        .with_guessed_format()
        .map_err(image::ImageError::from)
        .and_then(ImageReader::into_decoder);

    decoder.is_ok_and(|decoder| image::DynamicImage::from_decoder(decoder).is_ok())
}

pub struct Picture {
    pub image: Image,
    /// The size as a viewer sees it, after the camera's orientation is applied.
    pub width: f32,
    pub height: f32,
    orientation: Orientation,
}

/// How a refusal for the pixel limit starts.
const PIXELS_EXCEEDED: &str = "Image pixel budget exceeded";

/// Decoded bytes read for a header kept in text: room for the camera's EXIF segment and a colour
/// profile before the frame.
const HEADER_BYTES: usize = 64 * 1024;

impl Picture {
    /// A picture of a stored image `stored_width` by `stored_height`, sized as a viewer sees it.
    fn new(
        image: Image,
        stored_width: u32,
        stored_height: u32,
        orientation: Orientation,
    ) -> Picture {
        let turned = matches!(
            orientation,
            Orientation::Rotate90
                | Orientation::Rotate270
                | Orientation::Rotate90FlipH
                | Orientation::Rotate270FlipH
        );
        let (width, height) =
            if turned { (stored_height, stored_width) } else { (stored_width, stored_height) };

        Picture { image, width: width as f32, height: height as f32, orientation }
    }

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

/// Counts the pixels of each distinct compressed image a document embeds.
pub struct PixelBudget {
    used: u64,
    pictures: HashMap<[u8; 32], Arc<Picture>>,
    maximum: u64,
    interpolate: bool,
}

impl PixelBudget {
    pub fn new(maximum: u64) -> Self {
        PixelBudget { used: 0, pictures: HashMap::new(), maximum, interpolate: true }
    }

    /// For archival documents: images are not interpolated, and keep krilla's own objects.
    pub(crate) fn disable_interpolation(&mut self) {
        self.interpolate = false;
        crate::passthrough::disable();
    }

    /// Reads the format and size from the header, charges the budget, and prepares the image for
    /// embedding. Preparing decodes the pixels here, while the tree is built (`tree::build`), and
    /// recompresses them for the PDF; a picture prepared before from the same bytes, in the same
    /// cache scope and with the same interpolation, is reused instead (see [`IMAGES`]). The header
    /// checks run on every call; each digest is charged once per document.
    pub fn admit(&mut self, bytes: Vec<u8>) -> Result<Arc<Picture>, String> {
        self.admit_shared(bytes.into())
    }

    pub fn admit_shared(&mut self, data: ImageData) -> Result<Arc<Picture>, String> {
        crate::inspect::span(crate::inspect::Phase::Images, || self.admit_untimed(data))
    }

    /// A JPEG still in its request's text, admitted from its header alone when the PDF can carry
    /// it unchanged: it is decoded only while it is written (see `passthrough`). `None` when it
    /// has to be decoded first, as every other image is.
    fn admit_from_header(&mut self, data: &ImageData) -> Result<Option<Arc<Picture>>, String> {
        let head = data.prefix(HEADER_BYTES);
        let Ok(mut decoder) =
            ImageReader::with_format(Cursor::new(&*head), ImageFormat::Jpeg).into_decoder()
        else {
            return Ok(None);
        };
        let (stored_width, stored_height) = decoder.dimensions();
        let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
        drop(decoder);

        let Some(image) = crate::passthrough::placeholder(data, self.interpolate) else {
            return Ok(None);
        };
        let pixels = u64::from(stored_width) * u64::from(stored_height);
        // Stream the digest so passthrough JPEGs still do not allocate a decoded file.
        let digest = data.digest()?;
        if let Some(picture) = self.pictures.get(&digest) {
            return Ok(Some(picture.clone()));
        }
        self.charge(pixels)?;
        let picture = Arc::new(Picture::new(image, stored_width, stored_height, orientation));
        self.pictures.insert(digest, picture.clone());
        Ok(Some(picture))
    }

    fn admit_untimed(&mut self, data: ImageData) -> Result<Arc<Picture>, String> {
        if matches!(data, ImageData::Base64(_))
            && data.prefix(2).as_ref() == [0xFF, 0xD8]
            && let Some(picture) = self.admit_from_header(&data)?
        {
            return Ok(picture);
        }

        let bytes = data.bytes()?;
        drop(data);
        let digest: [u8; 32] = Sha256::digest(bytes.as_slice()).into();
        if let Some(picture) = self.pictures.get(&digest) {
            return Ok(picture.clone());
        }
        let unreadable = || "Unreadable image".to_string();
        let reader = ImageReader::new(Cursor::new(bytes.as_slice()))
            .with_guessed_format()
            .map_err(|_| unreadable())?;
        let format = match reader.format() {
            Some(
                format @ (ImageFormat::Png
                | ImageFormat::Jpeg
                | ImageFormat::Gif
                | ImageFormat::WebP),
            ) => format,
            Some(_) => return Err("Embedded images must be PNG, JPEG, GIF or WebP".into()),
            None => return Err(unreadable()),
        };
        let mut decoder = reader.into_decoder().map_err(|_| unreadable())?;
        let (stored_width, stored_height) = decoder.dimensions();

        // Only JPEG carries a camera orientation that viewers honour.
        let orientation = match format {
            ImageFormat::Jpeg => decoder.orientation().unwrap_or(Orientation::NoTransforms),
            _ => Orientation::NoTransforms,
        };

        let pixels = u64::from(stored_width) * u64::from(stored_height);
        let cost = retained_bound(format, &mut decoder, bytes.capacity(), pixels)
            .filter(|cost| *cost <= LARGEST_CACHED_IMAGE);

        drop(decoder);

        self.charge(pixels)?;

        // A JPEG the PDF can carry unchanged is written into it at the end, not held by krilla.
        if format == ImageFormat::Jpeg
            && let Some(image) =
                crate::passthrough::placeholder(&ImageData::Bytes(bytes.clone()), self.interpolate)
        {
            let picture = Arc::new(Picture::new(image, stored_width, stored_height, orientation));
            self.pictures.insert(digest, picture.clone());
            return Ok(picture);
        }

        let key = cost.map(|_| (crate::cache_scope::current(), digest, self.interpolate));

        if let Some(key) = &key
            && let Some(picture) = IMAGES.lock().ok().and_then(|mut cache| cache.get(key))
        {
            self.pictures.insert(digest, picture.clone());
            return Ok(picture);
        }

        let data: Arc<dyn AsRef<[u8]> + Send + Sync> = bytes;

        #[cfg(test)]
        tests::DECODES.with(|decodes| decodes.set(decodes.get() + 1));

        let image = match format {
            ImageFormat::Png => Image::from_png(data.into(), self.interpolate),
            ImageFormat::Jpeg => Image::from_jpeg(data.into(), self.interpolate),
            ImageFormat::Gif => Image::from_gif(data.into(), self.interpolate),
            ImageFormat::WebP => Image::from_webp(data.into(), self.interpolate),
            _ => return Err("Embedded images must be PNG, JPEG, GIF or WebP".into()),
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

        let picture =
            Arc::new(Picture { image, width: width as f32, height: height as f32, orientation });

        if let (Some(key), Some(cost)) = (key, cost)
            && let Ok(mut cache) = IMAGES.lock()
        {
            cache.insert(key, cost, picture.clone());
        }

        self.pictures.insert(digest, picture.clone());
        Ok(picture)
    }

    fn charge(&mut self, pixels: u64) -> Result<(), String> {
        let measured = self.used.saturating_add(pixels);
        if measured > self.maximum {
            return Err(format!(
                "{PIXELS_EXCEEDED}: measured {measured} pixels, limit {} pixels (PRESSJET_MAX_PIXELS)",
                self.maximum
            ));
        }
        self.used = measured;
        Ok(())
    }
}

/// The most entries [`IMAGES`] keeps.
const CACHED_IMAGES: usize = 64;
/// The most memory [`IMAGES`] keeps, in charged bytes (see [`retained_bound`]).
const CACHED_IMAGE_BYTES: usize = 32 << 20;
/// Pictures charged more than this are prepared for each document and never cached.
const LARGEST_CACHED_IMAGE: usize = 4 << 20;
/// Charged per entry for the picture's own structures, beyond its pixel data and profile.
const ENTRY_BYTES: usize = 1024;

/// What a prepared picture keeps for as long as it stays cached, from its header alone: an upper
/// bound, since krilla does not report it. A PNG keeps its pixels deflated, colour and alpha apart
/// and without PNG's row filters, so it can keep more than the file but never more than the raw
/// pixels plus deflate's stored-block overhead; the file itself is not kept. A JPEG keeps its file
/// (`file_capacity` is the capacity of the buffer that holds it). Either keeps its colour profile,
/// deflated. `None` when the profile cannot be read.
fn retained_bound(
    format: ImageFormat,
    decoder: &mut impl ImageDecoder,
    file_capacity: usize,
    pixels: u64,
) -> Option<usize> {
    let profile = match decoder.icc_profile().ok()? {
        Some(profile) => deflated_capacity(u64::try_from(profile.len()).ok()?)?,
        None => 0,
    };
    let data = match format {
        ImageFormat::Gif | ImageFormat::WebP => return None,
        ImageFormat::Png => deflated_capacity(
            pixels.checked_mul(u64::from(decoder.color_type().bytes_per_pixel()))?,
        )?,
        _ => u64::try_from(file_capacity).ok()?,
    };

    usize::try_from(data.checked_add(profile)?.checked_add(ENTRY_BYTES as u64)?).ok()
}

/// The most memory krilla's deflated copy of `length` bytes keeps, in one or two zlib streams.
/// Each stream is at most its input plus a header and checksum and a 5-byte header for every
/// stored block of at most 65 535 bytes. krilla returns each stream in the `Vec` the encoder
/// appended to, unshrunk; a `Vec` grown by appending holds less than twice its length (it
/// doubles, or grows to exactly the length needed), so the bound is twice the longest output.
fn deflated_capacity(length: u64) -> Option<u64> {
    length.checked_add(length / 1024 + 64)?.checked_mul(2)
}

/// A prepared picture by the cache scope of the render that prepared it (see
/// [`crate::with_cache_scope`]), the digest of its file, and whether it interpolates.
type ImageKey = ([u8; 8], [u8; 32], bool);

/// Recently used pictures, least recently used first, evicted by count and by the bytes they are
/// charged.
struct ImageCache {
    entries: VecDeque<(ImageKey, usize, Arc<Picture>)>,
    bytes: usize,
}

impl ImageCache {
    const fn new() -> ImageCache {
        ImageCache { entries: VecDeque::new(), bytes: 0 }
    }

    fn get(&mut self, key: &ImageKey) -> Option<Arc<Picture>> {
        let index = self.entries.iter().position(|(found, ..)| found == key)?;
        let entry = self.entries.remove(index)?;
        let picture = entry.2.clone();

        self.entries.push_back(entry);
        Some(picture)
    }

    /// Keeps `picture` unless it alone is charged more than [`LARGEST_CACHED_IMAGE`]. Dropping an
    /// entry only releases the cache's reference: a document still using the picture keeps it.
    fn insert(&mut self, key: ImageKey, cost: usize, picture: Arc<Picture>) {
        if cost > LARGEST_CACHED_IMAGE || self.entries.iter().any(|(found, ..)| *found == key) {
            return;
        }

        while self.entries.len() >= CACHED_IMAGES || self.bytes + cost > CACHED_IMAGE_BYTES {
            let Some((_, evicted, _)) = self.entries.pop_front() else { break };
            self.bytes -= evicted;
        }

        self.bytes += cost;
        self.entries.push_back((key, cost, picture));
    }
}

/// Pictures prepared in this process, so an image sent with every request (a logo) is decoded
/// and recompressed once. Entries are kept apart per cache scope: a caller never finds a picture
/// another caller prepared.
static IMAGES: Mutex<ImageCache> = Mutex::new(ImageCache::new());

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::sync::{Arc, Mutex};

    use serde_json::json;

    use super::{CACHED_IMAGE_BYTES, CACHED_IMAGES, IMAGES, LARGEST_CACHED_IMAGE, PixelBudget};
    use super::{ImageAssets, ImageChecker, ImageFormat, decode_base64};
    use crate::with_cache_scope;
    use base64::Engine;

    thread_local! {
        /// How many pictures this thread prepared from their pixels, cached ones included.
        pub(super) static DECODES: Cell<usize> = const { Cell::new(0) };
    }

    /// Serialises the tests that fill or measure the process-wide image cache.
    static CACHE_TESTS: Mutex<()> = Mutex::new(());

    fn decodes() -> usize {
        DECODES.with(Cell::get)
    }

    /// An RGB PNG of `width` by `height` made distinct by `seed`, solid apart from its first pixel.
    fn png(width: u32, height: u32, seed: u32) -> Vec<u8> {
        let mut image = image::RgbImage::from_pixel(width, height, image::Rgb([40, 90, 160]));
        image.put_pixel(0, 0, image::Rgb([seed as u8, (seed >> 8) as u8, (seed >> 16) as u8]));
        let mut bytes = std::io::Cursor::new(Vec::new());
        image.write_to(&mut bytes, ImageFormat::Png).expect("a PNG");
        bytes.into_inner()
    }

    #[test]
    fn checking_images_decodes_no_more_pixels_than_a_render_may() {
        let _serial = CACHE_TESTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let limits = crate::Limits { maximum_pixels: 30_000, ..crate::Limits::default() };
        let mut assets: ImageAssets =
            (0..10).map(|n| (format!("{n}"), png(100, 100, 7_000 + n).into())).collect();
        assets.insert("again".into(), png(100, 100, 7_000).into());
        let cut = png(100, 100, 7_100);
        assets.insert("cut".into(), cut[..cut.len() / 2].to_vec().into());
        let before = decodes();

        let checker = ImageChecker::new(Some(&assets), &limits);
        assert!(!checker.is_readable("cut"));
        assert!(!checker.is_readable("bm8gaW1hZ2U="));
        // A JPEG cut inside its header, past its frame.
        let mut jpeg = Vec::new();
        image::RgbImage::new(20, 20)
            .write_to(&mut std::io::Cursor::new(&mut jpeg), image::ImageFormat::Jpeg)
            .unwrap();
        let text = |bytes: &[u8]| base64::engine::general_purpose::STANDARD.encode(bytes);
        assert!(checker.is_readable(&text(&jpeg)));
        assert!(!checker.is_readable(&text(&jpeg[..300])));
        for name in (0..10).map(|n| n.to_string()).chain(["again".into()]) {
            assert!(checker.is_readable(&name), "{name}");
        }
        assert!(!checker.is_readable("cut"));
        assert!(decodes() - before <= 3, "{}", decodes() - before);
    }

    /// The logo of the `invoice-logo-png` benchmark case: a 200x80 RGBA gradient.
    fn logo() -> Vec<u8> {
        let image = image::RgbaImage::from_fn(200, 80, |x, y| {
            image::Rgba([(x * 255 / 199) as u8, (y * 255 / 79) as u8, ((x + y) % 256) as u8, 255])
        });
        let mut bytes = std::io::Cursor::new(Vec::new());
        image.write_to(&mut bytes, ImageFormat::Png).expect("a PNG");
        bytes.into_inner()
    }

    fn charged(bytes: &[u8]) -> usize {
        let reader =
            image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().unwrap();
        let format = reader.format().unwrap();
        let mut decoder = reader.into_decoder().unwrap();
        let (width, height) = image::ImageDecoder::dimensions(&decoder);
        let pixels = u64::from(width) * u64::from(height);
        super::retained_bound(format, &mut decoder, bytes.len(), pixels).unwrap()
    }

    #[test]
    fn inline_images_are_decoded_once_and_their_text_released() {
        use base64::Engine;

        let logo = logo();
        let text = base64::engine::general_purpose::STANDARD.encode(&logo);
        assert!(text.len() >= super::INLINE_IMAGE_MINIMUM_TEXT, "the fixture must be large enough");
        let image =
            |src: &str| json!({"type": "image", "properties": {"src": src}, "children": []});
        let broken = format!("{}#", &text[..text.len() - 1]);
        let mut layout = json!({"type": "document", "properties": {}, "children": [
            {"type": "page", "properties": {}, "children": [
                image(&text), image(&format!("data:image/png;base64,{text}")), image(&broken)
            ]}
        ]});

        let assets = super::take_inline_images(&mut layout);
        let sources: Vec<&str> = layout["children"][0]["children"]
            .as_array()
            .unwrap()
            .iter()
            .map(|node| node["properties"]["src"].as_str().unwrap())
            .collect();

        // The same image, plain and as a data URL, becomes one reference to one decoded copy.
        assert_eq!(assets.len(), 1);
        assert_eq!(sources[0], sources[1]);
        assert!(sources[0].starts_with("pressjet-inline-image:"));
        assert_eq!(assets[sources[0]].bytes().unwrap().as_slice(), logo.as_slice());
        // A source that does not decode is left for the tree to report where it is.
        assert_eq!(sources[2], broken);
    }

    #[test]
    fn the_same_png_is_decoded_once_across_documents() {
        let _serial = CACHE_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let bytes = logo();
        with_cache_scope(*b"decode-1", || {
            let before = decodes();
            let first = PixelBudget::new(1 << 20).admit(bytes.clone()).unwrap();
            let second = PixelBudget::new(1 << 20).admit(bytes.clone()).unwrap();
            assert_eq!(decodes() - before, 1, "the second document reuses the picture");
            assert!(Arc::ptr_eq(&first, &second));
        });
    }

    #[test]
    fn a_cached_picture_still_counts_toward_each_documents_pixel_budget() {
        let _serial = CACHE_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let bytes = logo();
        with_cache_scope(*b"budget-1", || {
            PixelBudget::new(1 << 20).admit(bytes.clone()).unwrap();
            let before = decodes();
            let mut budget = PixelBudget::new(200 * 80 + 100);
            budget.admit(bytes.clone()).unwrap();
            budget.admit(bytes.clone()).unwrap();
            let refusal = PixelBudget::new(200 * 80 - 1).admit(bytes.clone()).err().unwrap();
            assert!(
                refusal.contains("measured 16000 pixels, limit 15999 pixels (PRESSJET_MAX_PIXELS)"),
                "{refusal}"
            );
            assert_eq!(decodes(), before, "every refusal was a cache hit");
        });
    }

    #[test]
    fn interpolation_is_part_of_the_key() {
        let _serial = CACHE_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let bytes = png(16, 16, 7);
        with_cache_scope(*b"interp-1", || {
            let before = decodes();
            let smooth = PixelBudget::new(1 << 20).admit(bytes.clone()).unwrap();
            let mut exact = PixelBudget::new(1 << 20);
            exact.disable_interpolation();
            let crisp = exact.admit(bytes.clone()).unwrap();
            assert_eq!(decodes() - before, 2);
            assert!(!Arc::ptr_eq(&smooth, &crisp));
            let again = PixelBudget::new(1 << 20).admit(bytes.clone()).unwrap();
            assert!(Arc::ptr_eq(&smooth, &again));
        });
    }

    #[test]
    fn a_picture_cached_in_one_scope_is_prepared_again_in_another() {
        let _serial = CACHE_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let bytes = png(16, 16, 8);
        let before = decodes();
        let first =
            with_cache_scope(*b"tenant-a", || PixelBudget::new(1 << 20).admit(bytes.clone()));
        let other =
            with_cache_scope(*b"tenant-b", || PixelBudget::new(1 << 20).admit(bytes.clone()));
        let again =
            with_cache_scope(*b"tenant-a", || PixelBudget::new(1 << 20).admit(bytes.clone()));
        assert_eq!(decodes() - before, 2, "one preparation per scope");
        assert!(!Arc::ptr_eq(first.as_ref().unwrap(), other.as_ref().unwrap()));
        assert!(Arc::ptr_eq(first.as_ref().unwrap(), again.as_ref().unwrap()));
    }

    #[test]
    fn the_cache_never_exceeds_its_byte_cap() {
        let _serial = CACHE_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        // About 2.1 MiB charged each: 16 of them are more than the cap.
        assert!(charged(&png(600, 600, 0)) * 16 > CACHED_IMAGE_BYTES);
        assert!(charged(&png(600, 600, 0)) <= LARGEST_CACHED_IMAGE);
        with_cache_scope(*b"bytecap1", || {
            let mut held = Vec::new();
            for seed in 0..16 {
                held.push(PixelBudget::new(u64::MAX).admit(png(600, 600, seed)).unwrap());
                let cache = IMAGES.lock().unwrap();
                assert!(cache.bytes <= CACHED_IMAGE_BYTES, "after image {seed}");
                assert!(cache.entries.len() <= CACHED_IMAGES);
            }

            // The newest picture is kept, the oldest was evicted while still in use.
            let before = decodes();
            PixelBudget::new(u64::MAX).admit(png(600, 600, 15)).unwrap();
            assert_eq!(decodes(), before);
            PixelBudget::new(u64::MAX).admit(png(600, 600, 0)).unwrap();
            assert_eq!(decodes(), before + 1);
            assert_eq!(held[0].image.size(), (600, 600));
        });
    }

    #[test]
    fn a_picture_charged_over_the_entry_limit_is_used_but_not_cached() {
        let _serial = CACHE_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        // 1200x1200 RGB: 4.1 MiB of raw pixels (charged twice that), from a file of a few KiB.
        let bytes = png(1200, 1200, 1);
        assert!(bytes.len() < 64 * 1024);
        assert!(charged(&bytes) > LARGEST_CACHED_IMAGE);
        with_cache_scope(*b"largest1", || {
            let before = decodes();
            PixelBudget::new(u64::MAX).admit(bytes.clone()).unwrap();
            PixelBudget::new(u64::MAX).admit(bytes.clone()).unwrap();
            assert_eq!(decodes() - before, 2);
        });
    }

    #[test]
    fn repeated_large_picture_is_shared_within_one_document() {
        let _serial = CACHE_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let bytes = png(1200, 1200, 1);
        assert!(charged(&bytes) > LARGEST_CACHED_IMAGE);
        with_cache_scope(*b"largeone", || {
            let before = decodes();
            let mut budget = PixelBudget::new(1200 * 1200);
            let first = budget.admit(bytes.clone()).unwrap();
            let second = budget.admit(bytes.clone()).unwrap();
            assert!(std::sync::Arc::ptr_eq(&first, &second));
            assert_eq!(decodes() - before, 1);
        });
    }

    /// The charge must cover what a cached picture keeps. krilla embeds the recompressed pixels
    /// unchanged, so the image and soft-mask streams of a PDF are the lengths of what the picture
    /// holds. Their capacity is not observable; grown by appending, each buffer holds less than
    /// twice its length (the logo's 45 256-byte colour stream sits in a 65 536-byte buffer).
    #[test]
    fn the_charge_covers_what_a_prepared_png_keeps() {
        let mut cases =
            vec![(logo(), false), (png(300, 200, 3), false), (png_with_profile(), true)];
        cases.extend([1, 2, 4].map(|depth| (gray_png_with_transparency(depth), false)));

        for (bytes, has_profile) in cases {
            let src = base64::engine::general_purpose::STANDARD.encode(&bytes);
            let root = json!({"type":"document","properties":{},"children":[
                {"type":"page","properties":{},"children":[
                    {"type":"image","properties":{"src":src},"children":[]}
                ]}
            ]});
            let pdf = crate::layout::generate(Some(&root), None, &crate::Limits::default())
                .expect("a PDF");
            let document = lopdf::Document::load_mem(&pdf).expect("a readable PDF");
            let images: Vec<&lopdf::Stream> = document
                .objects
                .values()
                .filter_map(|object| object.as_stream().ok())
                .filter(|stream| {
                    stream.dict.get(b"Subtype").and_then(|kind| kind.as_name()).ok()
                        == Some(b"Image".as_slice())
                })
                .collect();
            // The colour profiles the images name: `/ColorSpace [/ICCBased <profile stream>]`,
            // directly or through a reference.
            let resolve = |object| document.dereference(object).ok().map(|(_, found)| found);
            let profiles: usize = images
                .iter()
                .filter_map(|image| resolve(image.dict.get(b"ColorSpace").ok()?)?.as_array().ok())
                .filter(|space| {
                    space.first().and_then(|name| name.as_name().ok())
                        == Some(b"ICCBased".as_slice())
                })
                .filter_map(|space| resolve(space.get(1)?)?.as_stream().ok())
                .map(|profile| profile.content.len())
                .sum();
            let kept = images.iter().map(|image| image.content.len()).sum::<usize>() + profiles;

            assert!(!images.is_empty());
            assert_eq!(profiles > 0, has_profile, "the profile is kept only when the PNG has one");
            assert!(2 * kept <= charged(&bytes), "{kept} kept, {} charged", charged(&bytes));
        }
    }

    /// An RGB PNG carrying an 8 KiB colour profile (iCCP) that does not compress, as a camera
    /// or editor writes one. krilla reads only the profile's version and colour space.
    fn png_with_profile() -> Vec<u8> {
        use image::ImageEncoder;

        let mut profile: Vec<u8> =
            (0..8192u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8).collect();
        profile[8] = 2;
        profile[9] = 0x10;
        profile[16..20].copy_from_slice(b"RGB ");
        let image = image::RgbImage::from_fn(120, 90, |x, y| image::Rgb([x as u8, y as u8, 99]));
        let mut bytes = Vec::new();
        let mut encoder = image::codecs::png::PngEncoder::new(&mut bytes);
        encoder.set_icc_profile(profile).expect("a profile");
        encoder
            .write_image(image.as_raw(), 120, 90, image::ExtendedColorType::Rgb8)
            .expect("a PNG");
        bytes
    }

    /// A 300x200 gray PNG of `depth` bits per pixel with one gray level transparent (tRNS):
    /// decoded, every pixel takes a byte of gray and a byte of alpha.
    fn gray_png_with_transparency(depth: u8) -> Vec<u8> {
        fn crc32(bytes: &[u8]) -> u32 {
            let mut crc = !0u32;
            for &byte in bytes {
                crc ^= u32::from(byte);
                for _ in 0..8 {
                    crc = if crc & 1 == 1 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
                }
            }
            !crc
        }

        let (width, height) = (300u32, 200u32);
        let row = (width as usize * usize::from(depth)).div_ceil(8);
        let mut raw = Vec::new();
        for y in 0..height as usize {
            raw.push(0);
            raw.extend((0..row).map(|x| (x * 37 + y * 11) as u8));
        }

        // A zlib stream of stored blocks, so no compressor is needed.
        let mut zlib = vec![0x78, 0x01];
        let chunks: Vec<&[u8]> = raw.chunks(65_535).collect();
        for (index, block) in chunks.iter().enumerate() {
            let length = block.len() as u16;
            zlib.push(u8::from(index + 1 == chunks.len()));
            zlib.extend(length.to_le_bytes());
            zlib.extend((!length).to_le_bytes());
            zlib.extend_from_slice(block);
        }
        let (mut a, mut b) = (1u32, 0u32);
        for &byte in &raw {
            a = (a + u32::from(byte)) % 65_521;
            b = (b + a) % 65_521;
        }
        zlib.extend(((b << 16) | a).to_be_bytes());

        let mut header = Vec::new();
        header.extend(width.to_be_bytes());
        header.extend(height.to_be_bytes());
        header.extend([depth, 0, 0, 0, 0]);

        let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
        for (kind, data) in
            [(b"IHDR", header), (b"tRNS", vec![0, 1]), (b"IDAT", zlib), (b"IEND", Vec::new())]
        {
            bytes.extend((data.len() as u32).to_be_bytes());
            let start = bytes.len();
            bytes.extend_from_slice(kind);
            bytes.extend(&data);
            let crc = crc32(&bytes[start..]);
            bytes.extend(crc.to_be_bytes());
        }
        bytes
    }

    #[test]
    fn unsupported_image_types_are_refused_before_decoder_setup() {
        let bytes = b"BM0000000000".to_vec();
        assert_eq!(
            super::PixelBudget::new(100).admit(bytes).err().as_deref(),
            Some("Embedded images must be PNG, JPEG, GIF or WebP")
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
