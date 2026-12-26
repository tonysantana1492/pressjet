//! JPEG images written straight into the finished PDF.
//!
//! krilla keeps every image it is given until the document is finished, serializes each into a
//! chunk of its own, and then copies every chunk into the PDF, so a document of photos is held
//! three times over while it is written. During a render that opts in ([`scope`]), a JPEG that a
//! PDF can carry unchanged (8 bits, gray or RGB) is handed to krilla as a 16×1 placeholder that
//! names it instead. Once krilla is done, [`finish`] copies the small PDF object by object,
//! replaces each placeholder with the JPEG it names, releases each JPEG once it is written, and
//! writes a new cross-reference table. The objects are the ones krilla writes for a JPEG.

use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{self, Write};
use std::ops::Range;

use krilla::image::{BitsPerComponent, CustomImage, Image, ImageColorspace};

use crate::images::ImageData;
use lopdf::xref::{XrefEntry, XrefType};

/// The first half of every placeholder's pixels. The second half is a hash of the JPEG.
const MAGIC: [u8; 8] = *b"PJ\x00jpeg\x01";
const PLACEHOLDER_WIDTH: u32 = 16;
/// How far into a JPEG its frame is looked for: room for EXIF and a colour profile.
const FRAME_SEARCH_BYTES: usize = 64 * 1024;

type Payload = [u8; 16];

/// What a placeholder stands for.
struct Entry {
    data: ImageData,
    width: u32,
    height: u32,
    gray: bool,
    interpolate: bool,
}

#[derive(Default)]
struct Registry {
    enabled: bool,
    entries: HashMap<Payload, Entry>,
}

thread_local! {
    static ACTIVE: RefCell<Option<Registry>> = const { RefCell::new(None) };
}

/// Runs `render` with JPEG placeholders allowed, then writes the JPEGs into the PDF it returns.
pub(crate) fn scope(render: impl FnOnce() -> Result<Vec<u8>, String>) -> Result<Output, String> {
    struct Restore(Option<Registry>);

    impl Drop for Restore {
        fn drop(&mut self) {
            ACTIVE.with(|active| *active.borrow_mut() = self.0.take());
        }
    }

    let previous = ACTIVE.with(|active| {
        active.borrow_mut().replace(Registry { enabled: true, ..Registry::default() })
    });
    let restore = Restore(previous);
    let pdf = render();
    let registry = ACTIVE.with(|active| active.borrow_mut().take()).unwrap_or_default();

    drop(restore);
    finish(pdf?, registry.entries)
}

/// Stops placeholders for the rest of this render: an archival document keeps krilla's own
/// image objects, which its validators check.
pub(crate) fn disable() {
    ACTIVE.with(|active| {
        if let Some(registry) = active.borrow_mut().as_mut() {
            registry.enabled = false;
        }
    });
}

/// Whether [`placeholder`] can carry `data` unchanged in a render that opts in.
pub(crate) fn carries(data: &ImageData) -> bool {
    jpeg_frame(&data.prefix(FRAME_SEARCH_BYTES)).is_some()
}

/// A placeholder for `data` when a render has opted in and the JPEG can be carried unchanged.
pub(crate) fn placeholder(data: &ImageData, interpolate: bool) -> Option<Image> {
    if !ACTIVE.with(|active| active.borrow().as_ref().is_some_and(|registry| registry.enabled)) {
        return None;
    }

    let (width, height, gray) = jpeg_frame(&data.prefix(FRAME_SEARCH_BYTES))?;
    let mut hasher = DefaultHasher::new();

    data.hash_identity(&mut hasher);

    let mut payload = [0; 16];
    payload[..8].copy_from_slice(&MAGIC);
    payload[8..].copy_from_slice(&hasher.finish().to_le_bytes());

    ACTIVE.with(|active| {
        let mut active = active.borrow_mut();
        let registry = active.as_mut().filter(|registry| registry.enabled)?;

        match registry.entries.get(&payload) {
            // Another JPEG with the same hash keeps krilla's own object.
            Some(entry) if !entry.data.same_identity(data) => return None,
            Some(entry) if entry.interpolate != interpolate => return None,
            Some(_) => {}
            None => {
                let entry = Entry { data: data.clone(), width, height, gray, interpolate };
                registry.entries.insert(payload, entry);
            }
        }

        Image::from_custom(Placeholder(payload), interpolate).ok()
    })
}

#[derive(Clone, Hash)]
struct Placeholder(Payload);

impl CustomImage for Placeholder {
    fn color_channel(&self) -> &[u8] {
        &self.0
    }

    fn alpha_channel(&self) -> Option<&[u8]> {
        None
    }

    fn bits_per_component(&self) -> BitsPerComponent {
        BitsPerComponent::Eight
    }

    fn size(&self) -> (u32, u32) {
        (PLACEHOLDER_WIDTH, 1)
    }

    fn icc_profile(&self) -> Option<&[u8]> {
        None
    }

    fn color_space(&self) -> ImageColorspace {
        ImageColorspace::Luma
    }
}

/// The width, height and whether it is gray of a baseline or progressive JPEG with 8-bit samples
/// and one or three components: what a PDF shows from the file alone, as krilla writes it.
/// Anything else (CMYK, 12-bit, no frame before the scan) is left to krilla.
fn jpeg_frame(data: &[u8]) -> Option<(u32, u32, bool)> {
    if !data.starts_with(&[0xFF, 0xD8]) {
        return None;
    }

    let mut at = 2;

    loop {
        while *data.get(at)? != 0xFF {
            at += 1;
        }
        while *data.get(at)? == 0xFF {
            at += 1;
        }

        let marker = *data.get(at)?;
        at += 1;

        if matches!(marker, 0x01 | 0xD0..=0xD7) {
            continue;
        }
        if matches!(marker, 0xD9 | 0xDA) {
            return None;
        }

        let length = usize::from(u16::from_be_bytes([*data.get(at)?, *data.get(at + 1)?]));
        let segment = data.get(at + 2..at + length)?;

        if matches!(marker, 0xC0..=0xCF) && !matches!(marker, 0xC4 | 0xC8 | 0xCC) {
            let [precision, height_high, height_low, width_high, width_low, components, ..] =
                *segment
            else {
                return None;
            };
            let height = u32::from(u16::from_be_bytes([height_high, height_low]));
            let width = u32::from(u16::from_be_bytes([width_high, width_low]));

            return (precision == 8 && width > 0 && height > 0 && matches!(components, 1 | 3))
                .then_some((width, height, components == 1));
        }

        at += length;
    }
}

/// The PDF with every placeholder replaced by the JPEG it names.
fn finish(pdf: Vec<u8>, entries: HashMap<Payload, Entry>) -> Result<Output, String> {
    if entries.is_empty() {
        return Ok(Output::Bytes(pdf));
    }

    let document = lopdf::Document::load_mem(&pdf).map_err(|_| "The PDF could not be written")?;
    // Each placeholder's object, found by what its pixels say.
    let mut replaced: HashMap<u32, Payload> = HashMap::new();

    for (&(id, generation), object) in &document.objects {
        let Ok(stream) = object.as_stream() else { continue };
        let dictionary = &stream.dict;
        let is = |key: &[u8], value: i64| {
            dictionary.get(key).and_then(lopdf::Object::as_i64).is_ok_and(|found| found == value)
        };

        if generation != 0
            || !dictionary
                .get(b"Subtype")
                .and_then(lopdf::Object::as_name)
                .is_ok_and(|n| n == b"Image")
            || !is(b"Width", i64::from(PLACEHOLDER_WIDTH))
            || !is(b"Height", 1)
        {
            continue;
        }

        let Ok(pixels) = stream.decompressed_content() else { continue };
        let Ok(payload) = Payload::try_from(pixels.as_slice()) else { continue };

        if entries.contains_key(&payload) {
            replaced.insert(id, payload);
        }
    }

    if replaced.is_empty() {
        return Ok(Output::Bytes(pdf));
    }

    match splice(pdf, &document, &replaced, entries) {
        Ok(spliced) => Ok(Output::Spliced(spliced)),
        Err((_, entries)) => rewrite(document, &replaced, &entries).map(Output::Bytes),
    }
}

/// The object krilla writes for a JPEG, without its number.
fn image_dictionary(entry: &Entry) -> String {
    format!(
        "<</Length {}/Type/XObject/Subtype/Image/Filter/DCTDecode/Width {}/Height {}/ColorSpace/{}{}/BitsPerComponent 8>>",
        entry.data.len(),
        entry.width,
        entry.height,
        if entry.gray { "DeviceGray" } else { "DeviceRGB" },
        if entry.interpolate { "/Interpolate true" } else { "" },
    )
}

/// A finished PDF: in memory, or the small PDF krilla wrote with the JPEGs to put in place of its
/// placeholders, written in order to any output (see [`Output::write_to`]).
pub enum Output {
    Bytes(Vec<u8>),
    Spliced(Splice),
}

impl Output {
    /// The PDF's length in bytes, known before it is written.
    pub fn len(&self) -> usize {
        match self {
            Output::Bytes(bytes) => bytes.len(),
            Output::Spliced(splice) => splice.length,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Writes the PDF. A spliced PDF writes each JPEG, decoding it from its request's text if it
    /// is still there, and releases it once written.
    pub fn write_to(self, output: &mut impl Write) -> io::Result<()> {
        match self {
            Output::Bytes(bytes) => output.write_all(&bytes),
            Output::Spliced(splice) => splice.write_to(output),
        }
    }

    /// The PDF in memory.
    pub fn into_bytes(self) -> Result<Vec<u8>, String> {
        match self {
            Output::Bytes(bytes) => Ok(bytes),
            Output::Spliced(splice) => {
                let mut bytes = Vec::with_capacity(splice.length);
                splice.write_to(&mut bytes).map_err(|_| "Invalid binary content".to_string())?;
                Ok(bytes)
            }
        }
    }
}

/// How the small PDF krilla wrote becomes the PDF: its parts in order, each JPEG in place of its
/// placeholder, then a new cross-reference table.
pub struct Splice {
    pdf: Vec<u8>,
    parts: Vec<Part>,
    entries: HashMap<Payload, Entry>,
    /// How many objects still name each JPEG, so it is released after its last one.
    remaining: HashMap<Payload, usize>,
    /// The cross-reference table, the trailer and the end of the file.
    tail: Vec<u8>,
    length: usize,
}

enum Part {
    Copy(Range<usize>),
    Image { header: String, payload: Payload },
}

const END_OF_IMAGE: &[u8] = b"\nendstream\nendobj\n";

impl Splice {
    fn write_to(mut self, output: &mut impl Write) -> io::Result<()> {
        for part in std::mem::take(&mut self.parts) {
            match part {
                Part::Copy(range) => output.write_all(&self.pdf[range])?,
                Part::Image { header, payload } => {
                    output.write_all(header.as_bytes())?;
                    self.entries[&payload].data.write_to(output)?;
                    output.write_all(END_OF_IMAGE)?;

                    let left = self.remaining.entry(payload).or_default();
                    *left = left.saturating_sub(1);
                    if *left == 0 {
                        self.entries.remove(&payload);
                    }
                }
            }
        }
        output.write_all(&self.tail)
    }
}

/// Plans the PDF krilla wrote with each JPEG in place of its placeholder and a new
/// cross-reference table. `None` when the file is not laid out as krilla writes it: one
/// cross-reference table, every object listed in it and none compressed.
fn splice(
    pdf: Vec<u8>,
    document: &lopdf::Document,
    replaced: &HashMap<u32, Payload>,
    entries: HashMap<Payload, Entry>,
) -> Result<Splice, (Vec<u8>, HashMap<Payload, Entry>)> {
    match plan(&pdf, document, replaced, &entries) {
        Some((parts, remaining, tail, length)) => {
            Ok(Splice { pdf, parts, entries, remaining, tail, length })
        }
        None => Err((pdf, entries)),
    }
}

#[allow(clippy::type_complexity)]
fn plan(
    pdf: &[u8],
    document: &lopdf::Document,
    replaced: &HashMap<u32, Payload>,
    entries: &HashMap<Payload, Entry>,
) -> Option<(Vec<Part>, HashMap<Payload, usize>, Vec<u8>, usize)> {
    let table = &document.reference_table;

    if !matches!(table.cross_reference_type, XrefType::CrossReferenceTable)
        || document.trailer.has(b"Prev")
        || document.trailer.has(b"XRefStm")
    {
        return None;
    }

    let size = u32::try_from(document.trailer.get(b"Size").ok()?.as_i64().ok()?).ok()?;
    let mut objects = Vec::with_capacity(size as usize);

    for id in 1..size {
        match table.entries.get(&id)? {
            XrefEntry::Normal { offset, generation: 0 } => objects.push((*offset as usize, id)),
            _ => return None,
        }
    }

    objects.sort_unstable();

    let xref = document.xref_start;
    let trailer = xref + find(pdf.get(xref..)?, b"trailer")?;
    let tail_start = trailer + find(pdf.get(trailer..)?, b"startxref")?;
    let first = objects.first()?.0;

    if first == 0 || objects.last()?.0 >= xref {
        return None;
    }

    let mut parts = Vec::with_capacity(objects.len() + 1);
    let mut offsets = vec![0usize; size as usize];
    let mut remaining: HashMap<Payload, usize> = HashMap::new();
    let mut written = first;

    parts.push(Part::Copy(0..first));

    for (index, &(offset, id)) in objects.iter().enumerate() {
        let end = objects.get(index + 1).map_or(xref, |next| next.0);

        offsets[id as usize] = written;
        match replaced.get(&id) {
            Some(payload) => {
                let entry = entries.get(payload)?;
                let header = format!("{id} 0 obj\n{}\nstream\n", image_dictionary(entry));

                written += header.len() + entry.data.len() + END_OF_IMAGE.len();
                *remaining.entry(*payload).or_default() += 1;
                parts.push(Part::Image { header, payload: *payload });
            }
            None => {
                written += end.checked_sub(offset)?;
                // Neighbouring copies are written as one.
                match parts.last_mut() {
                    Some(Part::Copy(range)) if range.end == offset => range.end = end,
                    _ => parts.push(Part::Copy(offset..end)),
                }
            }
        }
    }

    let mut tail = Vec::with_capacity(32 + 20 * size as usize + (tail_start - trailer));
    write!(tail, "xref\n0 {size}\n0000000000 65535 f\r\n").ok()?;
    for offset in &offsets[1..] {
        write!(tail, "{offset:010} 00000 n\r\n").ok()?;
    }
    tail.extend_from_slice(&pdf[trailer..tail_start]);
    write!(tail, "startxref\n{written}\n%%EOF").ok()?;

    let length = written + tail.len();
    Some((parts, remaining, tail, length))
}

/// The general path: replaces each placeholder in the parsed document and writes it again.
fn rewrite(
    mut document: lopdf::Document,
    replaced: &HashMap<u32, Payload>,
    entries: &HashMap<Payload, Entry>,
) -> Result<Vec<u8>, String> {
    use lopdf::{Dictionary, Object, Stream};

    for (&id, payload) in replaced {
        let entry = &entries[payload];
        let mut dictionary = Dictionary::new();

        dictionary.set("Type", Object::Name(b"XObject".to_vec()));
        dictionary.set("Subtype", Object::Name(b"Image".to_vec()));
        dictionary.set("Filter", Object::Name(b"DCTDecode".to_vec()));
        dictionary.set("Width", i64::from(entry.width));
        dictionary.set("Height", i64::from(entry.height));
        dictionary.set(
            "ColorSpace",
            Object::Name(if entry.gray { b"DeviceGray".to_vec() } else { b"DeviceRGB".to_vec() }),
        );
        if entry.interpolate {
            dictionary.set("Interpolate", true);
        }
        dictionary.set("BitsPerComponent", 8);

        let bytes = entry.data.bytes()?;
        let stream = Stream::new(dictionary, bytes.as_ref().clone()).with_compression(false);
        document.objects.insert((id, 0), Object::Stream(stream));
    }

    let mut output = Vec::new();
    document.save_to(&mut output).map_err(|_| "The PDF could not be written")?;
    Ok(output)
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|window| window == needle)
}

#[cfg(test)]
mod tests {
    use base64::Engine;
    use base64::engine::general_purpose::STANDARD;
    use image::{DynamicImage, GrayImage, ImageFormat, RgbImage};
    use serde_json::{Value, json};

    use super::jpeg_frame;
    use crate::limits::Limits;

    fn jpeg(image: DynamicImage) -> Vec<u8> {
        let mut bytes = std::io::Cursor::new(Vec::new());
        image.write_to(&mut bytes, ImageFormat::Jpeg).expect("a JPEG");
        bytes.into_inner()
    }

    fn rgb(seed: u8) -> Vec<u8> {
        jpeg(DynamicImage::ImageRgb8(RgbImage::from_fn(64, 48, |x, y| {
            image::Rgb([(x * 4) as u8, (y * 5) as u8, seed])
        })))
    }

    fn gray() -> Vec<u8> {
        jpeg(DynamicImage::ImageLuma8(GrayImage::from_fn(30, 20, |x, y| {
            image::Luma([(x * 8 + y) as u8])
        })))
    }

    /// A start of frame with `precision` bits and `components` components, then the end marker.
    fn frame(precision: u8, components: u8) -> Vec<u8> {
        let mut bytes = vec![0xFF, 0xD8, 0xFF, 0xC0];
        let length = 8 + 3 * u16::from(components);
        bytes.extend_from_slice(&length.to_be_bytes());
        bytes.extend_from_slice(&[precision, 0, 2, 0, 3, components]);
        for component in 0..components {
            bytes.extend_from_slice(&[component + 1, 0x11, 0]);
        }
        bytes.extend_from_slice(&[0xFF, 0xD9]);
        bytes
    }

    #[test]
    fn reads_the_frame_of_jpegs_a_pdf_carries_unchanged() {
        assert_eq!(jpeg_frame(&rgb(1)), Some((64, 48, false)));
        assert_eq!(jpeg_frame(&gray()), Some((30, 20, true)));
        assert_eq!(jpeg_frame(&frame(8, 3)), Some((3, 2, false)));
        // CMYK needs krilla's decode array; 12-bit samples are left to krilla too.
        assert_eq!(jpeg_frame(&frame(8, 4)), None);
        assert_eq!(jpeg_frame(&frame(12, 3)), None);
        assert_eq!(jpeg_frame(b"\x89PNG\r\n"), None);
        assert_eq!(jpeg_frame(&[0xFF, 0xD8, 0xFF]), None);
    }

    fn render(images: &[&[u8]], properties: Value) -> lopdf::Document {
        let children: Vec<Value> = images
            .iter()
            .map(|bytes| {
                json!({"type": "image", "properties": {
                    "src": STANDARD.encode(bytes), "style": {"width": 120, "height": 90}
                }, "children": []})
            })
            .collect();
        let layout = json!({"type": "document", "properties": properties, "children": [
            {"type": "page", "properties": {}, "children": children}
        ]});
        let pdf = crate::generate(Some(&layout), None, &Limits::default())
            .unwrap_or_else(|reason| panic!("no PDF: {reason}"));

        lopdf::Document::load_mem(&pdf).expect("a PDF that parses")
    }

    /// Every image object: its filter, color space (`ICC` for a profile krilla refers to) and
    /// stream bytes.
    fn images(document: &lopdf::Document) -> Vec<(Vec<u8>, Vec<u8>, Vec<u8>)> {
        let name = |stream: &lopdf::Stream, key: &[u8]| match stream.dict.get(key) {
            Ok(lopdf::Object::Reference(_)) => b"ICC".to_vec(),
            found => found.and_then(lopdf::Object::as_name).map(<[u8]>::to_vec).unwrap(),
        };
        let mut found: Vec<_> = document
            .objects
            .values()
            .filter_map(|object| object.as_stream().ok())
            .filter(|stream| {
                stream.dict.get(b"Subtype").and_then(lopdf::Object::as_name).ok()
                    == Some(b"Image".as_slice())
            })
            .map(|stream| {
                (name(stream, b"Filter"), name(stream, b"ColorSpace"), stream.content.clone())
            })
            .collect();
        found.sort();
        found
    }

    #[test]
    fn jpegs_are_written_unchanged_once_each_and_no_placeholder_remains() {
        let (first, second, gray) = (rgb(1), rgb(2), gray());
        let document = render(&[&first, &second, &first, &gray], json!({}));
        let mut expected = vec![
            (b"DCTDecode".to_vec(), b"DeviceRGB".to_vec(), first),
            (b"DCTDecode".to_vec(), b"DeviceRGB".to_vec(), second),
            (b"DCTDecode".to_vec(), b"DeviceGray".to_vec(), gray),
        ];
        expected.sort();

        assert_eq!(images(&document), expected);
    }

    #[test]
    fn archival_documents_keep_krillas_own_image_objects() {
        let photo = rgb(3);
        let properties = json!({"title": "Archive", "lang": "en", "created": "2026-01-02T03:04:05Z",
            "conformance": "pdf-a-2b"});
        let document = render(&[&photo], properties);

        // krilla's object refers to the output intent's profile; a placeholder would name DeviceRGB.
        assert_eq!(images(&document), vec![(b"DCTDecode".to_vec(), b"ICC".to_vec(), photo)]);
    }
}
